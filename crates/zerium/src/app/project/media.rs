//! Lifetime and scheduling of automatic project metadata refreshes.

use std::{path::PathBuf, time::Duration};

use futures::{FutureExt as _, StreamExt as _, channel::mpsc};
use gpui::{AppContext as _, Context, Entity, Subscription, Task};
use zerium_core::project::TimelineEditor;

use crate::{
    app::project::ProjectSession, engine::input::MediaReadings,
    ui::workspace::notifications::UiNotifications,
};

enum RefreshRequest {
    Refresh,
    Retry(PathBuf),
}

pub(crate) struct MediaMetadataController {
    requests: mpsc::UnboundedSender<RefreshRequest>,
    _task: Task<()>,
    _editor_subscription: Subscription,
}

impl MediaMetadataController {
    pub(crate) fn new(
        editor: Entity<TimelineEditor>,
        session: Entity<ProjectSession>,
        notifications: Entity<UiNotifications>,
        cx: &mut Context<Self>,
    ) -> Self {
        let (requests, mut receiver) = mpsc::unbounded();
        // Replacing the editor document also advances its revision, even on a reload.
        let mut revision = editor.read(cx).project_revision();
        let editor_subscription = cx.observe(&editor, {
            let requests = requests.clone();
            move |_, editor, cx| {
                let next = editor.read(cx).project_revision();
                if next != revision {
                    revision = next;
                    let _ = requests.unbounded_send(RefreshRequest::Refresh);
                }
            }
        });
        let task = cx.spawn(async move |_, cx| {
            let mut readings = MediaReadings::default();
            let mut observed_session = None;
            let mut observed_revision = None;
            loop {
                let current_session = session.read_with(cx, |session, _| session.id());
                if observed_session != Some(current_session) {
                    readings = MediaReadings::default();
                    observed_revision = None;
                    observed_session = Some(current_session);
                }
                let snapshot = editor.read_with(cx, |editor, _| editor.snapshot());
                let revision = snapshot.project_revision();
                let (updated, baseline, mut refresh) = cx
                    .background_spawn(async move {
                        if observed_revision != Some(revision) {
                            readings.set_sources(snapshot.project_media_dependencies());
                        }
                        let refresh = readings.refresh(snapshot.media_cache());
                        (readings, snapshot, refresh)
                    })
                    .await;
                readings = updated;
                observed_revision = Some(revision);
                if session.read_with(cx, |session, _| session.id()) == current_session {
                    editor.update(cx, |editor, cx| {
                        // An import can publish while discovery is running.
                        refresh.retain_unmodified(baseline.media_cache(), editor.media_cache());
                        drop(baseline);
                        if editor.update_media(&refresh.files, &refresh.invalidated) {
                            cx.notify();
                        }
                        for (_, error) in refresh.errors {
                            notifications.update(cx, |notifications, cx| {
                                notifications.push(error.to_string(), cx)
                            });
                        }
                    });
                }
                // One worker handles both edit requests and periodic checks. Batch
                // rapid project changes before taking the next snapshot. Retries
                // arriving during a probe are consumed afterward.
                futures::select_biased! {
                    request = receiver.next().fuse() => match request {
                        Some(RefreshRequest::Retry(path)) => readings.retry(&path),
                        Some(RefreshRequest::Refresh) => {
                            cx.background_executor().timer(Duration::from_millis(50)).await;
                        },
                        None => break,
                    },
                    _ = cx.background_executor().timer(Duration::from_secs(1)).fuse() => {},
                }
                while let Some(Some(request)) = receiver.next().now_or_never() {
                    if let RefreshRequest::Retry(path) = request {
                        readings.retry(&path);
                    }
                }
            }
        });
        Self {
            requests,
            _task: task,
            _editor_subscription: editor_subscription,
        }
    }

    pub(crate) fn retry(&self, path: PathBuf) {
        let _ = self.requests.unbounded_send(RefreshRequest::Retry(path));
    }
}

//! Own an export job, its progress, cancellation, and project-operation lifetime.
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use futures::StreamExt as _;
use gpui::{Context, Entity, Subscription, Task};
use rust_i18n::t;
use zerium_core::{project::TimelineEditor, time::clock};

use crate::{
    app::{
        export::{ExportError, ExportEvent, ExportTarget, start_timeline_export},
        project::{
            ProjectActivity, ProjectOperation, ProjectSession, ProjectSessionEntityExt as _,
            ProjectSessionId,
        },
        rendering::RenderRuntime,
    },
    ui::workspace::notifications::UiNotifications,
};

pub(crate) struct ExportController {
    editor: Entity<TimelineEditor>,
    render_runtime: Entity<RenderRuntime>,
    session: Entity<ProjectSession>,
    session_id: ProjectSessionId,
    notifications: Entity<UiNotifications>,
    job: Option<ExportJob>,
    _session_subscription: Subscription,
}

struct ExportJob {
    cancelled: Arc<AtomicBool>,
    completed_frames: u64,
    total_frames: u64,
    _task: Task<()>,
}

impl Drop for ExportJob {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

pub(crate) struct ExportProgress {
    pub(crate) completed_frames: u64,
    pub(crate) total_frames: u64,
    pub(crate) cancelling: bool,
}

impl ExportController {
    pub(crate) fn new(
        editor: Entity<TimelineEditor>,
        render_runtime: Entity<RenderRuntime>,
        session: Entity<ProjectSession>,
        notifications: Entity<UiNotifications>,
        cx: &mut Context<Self>,
    ) -> Self {
        let session_id = session.read(cx).id();
        let subscription = cx.observe(&session, |this, session, cx| {
            let session_id = session.read(cx).id();
            if this.session_id != session_id {
                this.session_id = session_id;
                this.job = None;
            }
            cx.notify();
        });
        Self {
            editor,
            render_runtime,
            session,
            session_id,
            notifications,
            job: None,
            _session_subscription: subscription,
        }
    }

    pub(crate) fn progress(&self) -> Option<ExportProgress> {
        let job = self.job.as_ref()?;
        Some(ExportProgress {
            completed_frames: job.completed_frames,
            total_frames: job.total_frames,
            cancelling: job.cancelled.load(Ordering::Relaxed),
        })
    }

    pub(crate) fn cancel(&self, cx: &mut Context<Self>) {
        if let Some(job) = &self.job {
            job.cancelled.store(true, Ordering::Relaxed);
            cx.notify();
        }
    }

    pub(crate) fn start_export(&mut self, target: ExportTarget, cx: &mut Context<Self>) {
        if self.job.is_some() {
            return;
        }
        let snapshot = self.editor.read(cx).snapshot();
        let renderer = match self.render_runtime.update(cx, |backend, _| {
            backend.export_session(snapshot.export_settings())
        }) {
            Ok(renderer) => renderer,
            Err(_) => {
                let message = t!("export.gpu_renderer_unavailable").to_string();
                self.notifications
                    .update(cx, |notifications, cx| notifications.push(message, cx));
                cx.notify();
                return;
            }
        };
        let session = self.session.clone();
        let operation = session.begin_operation(cx, ProjectActivity::Export);
        let cancelled = Arc::new(AtomicBool::new(false));
        let total_frames = snapshot.end_frame_exclusive().get() as u64;
        let cancel_signal = cancelled.clone();
        let task = cx.spawn(async move |controller, cx| {
            if !session.read_with(cx, |session, _| session.operation_is_current(operation)) {
                return;
            }
            let result = async {
                let output = target.path.clone();
                let mut progress_rx = start_timeline_export(snapshot, renderer, target, cancelled)?;
                let started = clock::now();
                let result = loop {
                    match progress_rx.next().await {
                        Some(ExportEvent::Frame(completed)) => {
                            let _ = controller.update(cx, |controller, cx| {
                                controller.update_progress(operation, completed, cx);
                            });
                        }
                        Some(ExportEvent::Finished(result)) => break result,
                        None => {
                            break Err(ExportError::WorkerStopped { worker: "export" });
                        }
                    }
                };
                result?;
                let fps = total_frames as f64 / (clock::now() - started).get().max(f64::EPSILON);
                let message = t!(
                    "export.complete",
                    name = output_name(&output),
                    fps = format!("{fps:.1}")
                )
                .to_string();
                Ok((message, output))
            }
            .await;
            let _ = controller.update(cx, |controller, cx| {
                controller.finish_export(operation, result, cx);
            });
        });
        self.job = Some(ExportJob {
            cancelled: cancel_signal,
            completed_frames: 0,
            total_frames,
            _task: task,
        });
        cx.notify();
    }

    fn update_progress(
        &mut self,
        operation: ProjectOperation,
        completed: u64,
        cx: &mut Context<Self>,
    ) {
        if let Some(job) = &mut self.job
            && self.session.read(cx).operation_is_current(operation)
        {
            job.completed_frames = completed.min(job.total_frames);
            cx.notify();
        }
    }

    fn finish_export(
        &mut self,
        operation: ProjectOperation,
        result: Result<(String, PathBuf), ExportError>,
        cx: &mut Context<Self>,
    ) {
        if !self.session.finish_operation(cx, operation) {
            return;
        }
        self.job = None;
        cx.notify();
        match result {
            Ok((message, output)) => {
                self.notifications.update(cx, |notifications, cx| {
                    notifications.push_success_with_file(message, output, cx);
                });
            }
            Err(ExportError::Cancelled) => {}
            Err(error) => {
                self.notifications.update(cx, |notifications, cx| {
                    notifications.push(t!("export.failed", error = error).to_string(), cx);
                });
            }
        }
    }
}

fn output_name(path: &std::path::Path) -> &str {
    path.file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("output")
}

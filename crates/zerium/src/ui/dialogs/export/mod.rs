//! Export options, destination selection, and overwrite confirmation.
mod dialog;
mod range;
mod resolution;

use gpui::{Context, Entity, Subscription, Task};
use zerium_core::project::TimelineEditor;

use crate::{
    app::{export::controller::ExportController, project::ProjectSession},
    ui::workspace::notifications::UiNotifications,
};

pub(crate) struct ExportDialog {
    editor: Entity<TimelineEditor>,
    export: Entity<ExportController>,
    session: Entity<ProjectSession>,
    notifications: Entity<UiNotifications>,
    destination_task: Option<Task<()>>,
    _session_subscription: Subscription,
}

impl ExportDialog {
    pub(crate) fn new(
        editor: Entity<TimelineEditor>,
        export: Entity<ExportController>,
        session: Entity<ProjectSession>,
        notifications: Entity<UiNotifications>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut session_id = session.read(cx).id();
        let subscription = cx.observe(&session, move |this, session, cx| {
            let next = session.read(cx).id();
            if next != session_id {
                session_id = next;
                this.destination_task = None;
                cx.notify();
            }
        });
        Self {
            editor,
            export,
            session,
            notifications,
            destination_task: None,
            _session_subscription: subscription,
        }
    }
}

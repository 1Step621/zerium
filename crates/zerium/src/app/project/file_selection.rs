//! File selection lifetime and application to project properties and scene arguments.
use std::path::PathBuf;

use gpui::{Context, Entity, Subscription, Task, Window};
use rust_i18n::t;
use zerium_core::{
    project::{EditContext, ScalarAddress, SceneId, TimelineEditor},
    property::{PropertyUi, ScalarPropertyType, ScalarValue},
};

use crate::{
    app::project::{
        ProjectActivity, ProjectOperation, ProjectSession, ProjectSessionEntityExt as _,
        TimelineEditorEntityExt as _, media::MediaMetadataController,
    },
    ui::workspace::notifications::UiNotifications,
};

#[derive(Clone)]
pub(crate) enum FileTarget {
    Property(ScalarAddress),
    Argument {
        scene_id: SceneId,
        argument_id: String,
    },
}

impl FileTarget {
    fn ui<'a>(&self, editor: &'a TimelineEditor) -> Option<&'a PropertyUi> {
        let scalar = match self {
            Self::Argument {
                scene_id,
                argument_id,
            } => {
                if editor.active_scene_id() != *scene_id {
                    return None;
                }
                editor.scene(*scene_id)?.argument(argument_id)?.scalar()
            }
            Self::Property(address) => {
                if !editor.is_item_selected(address.item_id()) {
                    return None;
                }
                editor.scalar_schema(address)?
            }
        };
        (scalar.ty() == ScalarPropertyType::File).then_some(scalar.ui())
    }
}

struct FileSelection {
    operation: ProjectOperation,
    target: FileTarget,
    context: EditContext,
    _task: Task<()>,
}

pub(crate) struct FileSelectionController {
    editor: Entity<TimelineEditor>,
    metadata: Entity<MediaMetadataController>,
    session: Entity<ProjectSession>,
    notifications: Entity<UiNotifications>,
    selection: Option<FileSelection>,
    _subscriptions: Vec<Subscription>,
}

impl FileSelectionController {
    pub(crate) fn new(
        editor: Entity<TimelineEditor>,
        metadata: Entity<MediaMetadataController>,
        session: Entity<ProjectSession>,
        notifications: Entity<UiNotifications>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut session_id = session.read(cx).id();
        let session_subscription = cx.observe(&session, move |this, session, cx| {
            let next = session.read(cx).id();
            if next != session_id {
                session_id = next;
                this.cancel_selection(cx);
            }
        });
        let editor_subscription = cx.observe(&editor, |this, editor, cx| {
            let editor = editor.read(cx);
            if this.selection.as_ref().is_some_and(|selection| {
                !selection.context.is_current(editor) || selection.target.ui(editor).is_none()
            }) {
                this.cancel_selection(cx);
            }
        });
        Self {
            editor,
            metadata,
            session,
            notifications,
            selection: None,
            _subscriptions: vec![session_subscription, editor_subscription],
        }
    }

    pub(crate) fn is_selecting(&self) -> bool {
        self.selection.is_some()
    }

    fn cancel_selection(&mut self, cx: &mut Context<Self>) {
        let Some(selection) = self.selection.take() else {
            return;
        };
        self.session.finish_operation(cx, selection.operation);
        cx.notify();
    }

    pub(crate) fn choose(
        &mut self,
        target: FileTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_selecting() {
            return;
        }
        let editor = self.editor.read(cx);
        let Some(ui) = target.ui(editor) else {
            return;
        };
        let context = editor.edit_context();
        let directory = ui.selects_directory();
        let mut dialog = rfd::AsyncFileDialog::new().set_parent(window).set_title(
            if directory {
                t!("inspector.choose_folder")
            } else {
                t!("edit.choose_file")
            }
            .to_string(),
        );
        // macOS merges filters instead of offering an unrestricted alternative.
        if cfg!(not(target_os = "macos")) && !ui.extensions().is_empty() {
            dialog = dialog
                .add_filter(t!("inspector.suggested_files").to_string(), ui.extensions())
                .add_filter(t!("inspector.all_files").to_string(), &["*"]);
        }
        let selection = async move {
            if directory {
                dialog.pick_folder().await
            } else {
                dialog.pick_file().await
            }
        };
        let operation = self
            .session
            .begin_operation(cx, ProjectActivity::SelectFile);
        let task = cx.spawn(async move |controller, cx| {
            let path = selection.await.map(|file| file.path().to_path_buf());
            let _ = controller.update(cx, |this, cx| {
                this.finish_selection(operation, path, cx);
            });
        });
        self.selection = Some(FileSelection {
            operation,
            target,
            context,
            _task: task,
        });
        cx.notify();
    }

    fn finish_selection(
        &mut self,
        operation: ProjectOperation,
        path: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        let Some(selection) = self
            .selection
            .take_if(|selection| selection.operation == operation)
        else {
            return;
        };
        cx.notify();
        if !self.session.finish_operation(cx, operation) {
            return;
        }
        let editor = self.editor.read(cx);
        if !selection.context.is_current(editor) || selection.target.ui(editor).is_none() {
            return;
        }
        if let Some(path) = path {
            self.metadata.read(cx).retry(path.clone());
            self.set_file(selection.target, Some(path), cx);
        }
    }

    pub(crate) fn set_file(
        &mut self,
        target: FileTarget,
        path: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        let result = self
            .editor
            .try_update_if_changed(cx, |editor| target.apply(editor, path));
        if let Err(error) = result {
            self.notifications
                .update(cx, |notifs, cx| notifs.push(error, cx));
        }
    }
}

impl FileTarget {
    fn apply(self, editor: &mut TimelineEditor, path: Option<PathBuf>) -> Result<bool, String> {
        if self.ui(editor).is_none() {
            return Ok(false);
        }
        let value = ScalarValue::File(path);
        match self {
            FileTarget::Argument { argument_id, .. } => editor
                .update_scene_argument_default(&argument_id, value)
                .map_err(|error| error.to_string()),
            FileTarget::Property(address) => editor
                .edit_property(&address, value)
                .map_err(|error| error.to_string()),
        }
    }
}

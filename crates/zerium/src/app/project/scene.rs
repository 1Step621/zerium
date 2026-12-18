//! Scene import preserves the current project and its save location.
use gpui::Context;
use rust_i18n::t;
use zerium_core::project::persistence::LoadedScene;

use crate::app::project::ProjectController;

impl ProjectController {
    pub(crate) fn apply_scene(&mut self, scene: LoadedScene, cx: &mut Context<Self>) {
        let result = self.editor.update(cx, |editor, cx| {
            let id = scene.import(editor)?;
            let name = editor
                .scene(id)
                .expect("imported scene exists")
                .name()
                .to_owned();
            cx.notify();
            Ok::<_, zerium_core::project::TimelineEditError>(name)
        });
        self.notifications
            .update(cx, |notifications, cx| match result {
                Ok(name) => notifications
                    .push_success(t!("scene.import_complete", name = name).to_string(), cx),
                Err(error) => {
                    notifications.push(t!("scene.import_failed", error = error).to_string(), cx)
                }
            });
    }
}

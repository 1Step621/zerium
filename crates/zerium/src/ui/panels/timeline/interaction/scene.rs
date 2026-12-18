use gpui::{ClickEvent, Context, Window};
use rust_i18n::t;
use zerium_core::project::SceneId;

use crate::{app::project::TimelineEditorEntityExt as _, ui::panels::timeline::Timeline};

impl Timeline {
    pub(crate) fn switch_scene(&mut self, scene_id: SceneId, cx: &mut Context<Self>) {
        if self.editor.read(cx).active_scene_id() == scene_id {
            return;
        }
        self.stop_playback(cx);
        self.editor
            .update_if_changed(cx, |editor| editor.switch_scene(scene_id));
    }

    pub(crate) fn group_selected_as_scene(&mut self, cx: &mut Context<Self>) {
        self.stop_playback(cx);
        self.editor.update(cx, |editor, cx| {
            let ids = editor.selected_item_ids();
            if editor
                .group_items_as_scene(&ids, t!("timeline.new_scene").as_ref())
                .is_some()
            {
                cx.notify();
            }
        });
    }

    pub(crate) fn delete_empty_scene(
        &mut self,
        _: &ClickEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.stop_playback(cx);
        self.editor.update_if_changed(cx, |editor| {
            let scene_id = editor.active_scene_id();
            if !editor.scene(scene_id).is_some_and(|scene| scene.is_empty()) {
                return false;
            }
            editor.delete_scene(scene_id)
        });
    }
}

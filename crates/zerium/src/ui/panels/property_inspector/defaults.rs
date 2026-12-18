//! Inspector commands capture values; the app owns preference persistence.
use ::ui::menu::PopupMenu;
use rust_i18n::t;

use crate::{
    app::storage::config::{ConfigStore, defaults::DefaultsTarget},
    ui::panels::property_inspector::*,
};

impl PropertyInspector {
    pub(crate) fn defaults_menu(
        &self,
        menu: PopupMenu,
        effect_id: Option<EffectInstanceId>,
        cx: &Context<Self>,
    ) -> PopupMenu {
        let editor = self.editor.read(cx);
        let Some(item) = self.inspector_item_id(cx).and_then(|id| editor.item(id)) else {
            return menu;
        };
        let Some(target) = DefaultsTarget::for_item(item, effect_id) else {
            return menu;
        };
        let time = Time::from_frame(editor.playhead(), editor.frame_rate());
        let Some(values) = editor.sample_properties(item, effect_id, time) else {
            return menu;
        };
        let context = editor.edit_context();
        let inspector = cx.entity();
        menu.menu_handler_with_icon(
            t!("inspector.set_type_defaults").to_string(),
            IconName::FloppyDisk,
            move |_, cx| {
                inspector.update(cx, |this, cx| {
                    if !context.is_current(this.editor.read(cx)) {
                        return;
                    }
                    let result = ConfigStore::update(cx, |config| {
                        config.creation_defaults.store(&target, &values)
                    });
                    this.notifications
                        .update(cx, |notifications, cx| match result {
                            Ok(()) => notifications
                                .push_success(t!("inspector.defaults_saved").to_string(), cx),
                            Err(error) => notifications.push(
                                t!("inspector.defaults_save_failed", error = error).to_string(),
                                cx,
                            ),
                        });
                    cx.notify();
                });
            },
        )
    }
}

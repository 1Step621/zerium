use std::rc::Rc;

use ::ui::menu::PopupMenu;
use rust_i18n::t;
use zerium_core::project::EffectInstance;

use crate::{
    app::copy_buffer,
    ui::panels::{animation, property_inspector::*},
};

impl PropertyInspector {
    pub(crate) fn animation_timing_menu(
        &self,
        menu: PopupMenu,
        address: ScalarAddress,
        cx: &Context<Self>,
    ) -> PopupMenu {
        let editor = self.editor.read(cx);
        let context = editor.edit_context();
        let scope = self.scope;
        let inspector = cx.entity();
        animation::animation_timing_menu(
            menu.action_context(self.focus_handle.clone()),
            editor,
            Some(address.clone()),
            move |timing, cx| {
                inspector.update(cx, |this, cx| {
                    if SceneScope::read(&this.session, &this.editor, cx) != scope
                        || !context.is_current(this.editor.read(cx))
                        || this.inspector_item_id(cx) != Some(address.item_id())
                    {
                        return;
                    }
                    if this.editor.update_if_changed(cx, |editor| {
                        editor.set_property_animation_timing(&address, timing, editor.playhead())
                    }) {
                        this.select_animation(&address, cx);
                        cx.notify();
                    }
                });
            },
            cx,
        )
    }

    pub(crate) fn effect_menu(
        &self,
        menu: PopupMenu,
        effect_id: Option<EffectInstanceId>,
        cx: &Context<Self>,
    ) -> PopupMenu {
        let editor = self.editor.read(cx);
        let mut menu = menu.action_context(self.focus_handle.clone());
        if effect_id.is_some() {
            menu = self.defaults_menu(menu, effect_id, cx).separator();
        }
        let Some(item) = self.inspector_item_id(cx).and_then(|id| editor.item(id)) else {
            return menu;
        };
        if let Some(index) =
            effect_id.and_then(|id| item.effects().iter().position(|effect| effect.id() == id))
        {
            let choices = [
                ("clipboard.copy_effect", &item.effects()[index..index + 1]),
                ("clipboard.copy_following_effects", &item.effects()[index..]),
            ];
            for (label, effects) in choices {
                let copy = Rc::<[_]>::from(effects);
                menu = menu.menu_handler_with_icon(
                    t!(label).to_string(),
                    IconName::Copy,
                    move |_, cx| {
                        copy_buffer::store(cx, copy.clone());
                    },
                );
            }
        }
        let copy = copy_buffer::load::<Rc<[EffectInstance]>>(cx);
        let inspector = cx.entity();
        let item_id = item.id();
        let scope = self.scope;
        menu.when(effect_id.is_some(), |menu| menu.separator())
            .menu_handler_with_icon_and_disabled(
                t!("clipboard.paste_effects").to_string(),
                IconName::PasteClipboard,
                copy.is_none(),
                move |_, cx| {
                    let Some(copy) = &copy else { return };
                    inspector.update(cx, |this, cx| {
                        if SceneScope::read(&this.session, &this.editor, cx) != scope {
                            return;
                        }
                        let result = this.editor.try_update_if_changed(cx, |editor| {
                            editor.paste_effects(item_id, copy)
                        });
                        if let Err(error) = result {
                            this.notifications.update(cx, |notifications, cx| {
                                notifications.push(
                                    t!("clipboard.paste_failed", error = error).to_string(),
                                    cx,
                                );
                            });
                        }
                    });
                },
            )
    }
}

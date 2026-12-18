use rust_i18n::t;

use crate::ui::{components::input::choice::choice_menu, panels::property_inspector::*};

impl PropertyInspector {
    pub(crate) fn target_selector(&self, cx: &Context<Self>) -> gpui::AnyElement {
        let editor = self.editor.read(cx);
        let options = editor
            .selected_item_ids()
            .into_iter()
            .filter_map(|id| {
                let item = editor
                    .item(id)
                    .filter(|item| item.contains(editor.playhead()))?;
                let label = t!(
                    "inspector.item_option",
                    name = crate::ui::panels::timeline::item_label::item_label(editor, item)
                        .unwrap_or_default(),
                    layer = editor.item_layer(id)?.get() + 1,
                    frame = item.start().get(),
                )
                .to_string();
                Some((id, label))
            })
            .collect::<Vec<_>>();
        let current = self.inspector_item_id(cx);
        let label = options
            .iter()
            .find(|(id, _)| Some(*id) == current)
            .map(|(_, label)| label.clone())
            .unwrap_or_default();
        let colors = cx.theme().colors;
        let focused = self.inspector_selection.read(cx).effect(editor).is_none();
        choice_menu(
            Button::new("inspector-item-selector")
                .text()
                .h_6()
                .cursor_pointer()
                .child(
                    div()
                        .truncate()
                        .text_color(if focused {
                            colors.accent_foreground
                        } else {
                            colors.foreground
                        })
                        .child(label),
                )
                .tooltip(t!("inspector.item_target").to_string()),
            current,
            options,
            cx.listener(|this, item_id: &ItemId, window, cx| this.set_item(*item_id, window, cx)),
        )
        .into_any_element()
    }

    fn set_item(&mut self, item_id: ItemId, _window: &mut Window, cx: &mut Context<Self>) {
        let editor = self.editor.read(cx);
        let selectable = editor.is_item_selected(item_id)
            && editor
                .item(item_id)
                .is_some_and(|item| item.contains(editor.playhead()));
        if self.item_id == Some(item_id) || !selectable {
            return;
        }
        self.finish_number_drag(cx);
        self.item_id = Some(item_id);
        self.animation_selection
            .update(cx, |selection, cx| selection.clear(cx));
        self.sync_from_editor(cx);
    }
}

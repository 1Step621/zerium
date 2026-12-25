//! Text input identity and editing follow the row across timing edits.
use ::ui::{
    Sizable as _,
    input::{Input, InputEvent},
};
use gpui::{AnyElement, SharedString};

use super::*;
use crate::ui::components::input::{TextInput, TextOptions, set_input_text};

impl PlacementPanel {
    pub(super) fn set_target(&mut self, next: TextTarget, cx: &mut Context<Self>) {
        let Source::Text { target, .. } = &mut self.source else {
            return;
        };
        if target.as_ref() == Some(&next) || next.property_id(self.editor.read(cx)).is_none() {
            return;
        }
        *target = Some(next);
        self.reset_rows(cx);
        cx.notify();
    }

    pub(super) fn text_input(
        &self,
        address: ScalarAddress,
        text: String,
        bound: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let scope = self.scope;
        let layer = self.layer;
        let key = SharedString::from(format!("placement-{scope:?}-{layer:?}-{address:?}"));
        TextInput::view(
            key,
            &cx.entity(),
            text,
            TextOptions {
                multiline: Some((1, 6)),
                ..Default::default()
            },
            move |this, input, event, window, cx| {
                let editor = this.editor.read(cx);
                let Source::Text {
                    target: Some(target),
                    ..
                } = &this.source
                else {
                    return;
                };
                // An input event may arrive after the row was moved or its target changed.
                let id = address.item_id();
                if SceneScope::read(&this.session, &this.editor, cx) != scope
                    || this.layer != layer
                    || editor.item_layer(id) != layer
                    || !editor.item(id).is_some_and(|item| target.matches(item))
                    || target.property_id(editor) != Some(address.property().property_id())
                {
                    return;
                }
                match event {
                    InputEvent::Focus => this.select_row(id, cx),
                    InputEvent::Change if editor.binding_for(&address).is_none() => {
                        this.write_text(&address, input.read(cx).value().to_string(), cx);
                    }
                    InputEvent::Blur | InputEvent::PressEnter { .. } => {
                        if let Some(ScalarValue::String(text)) =
                            editor.property_value_at(&address, editor.playhead_time())
                        {
                            set_input_text(input, text, window, cx);
                        }
                        cx.notify();
                    }
                    _ => {}
                }
            },
            move |input| Input::new(input).small().disabled(bound).into_any_element(),
        )
    }

    fn write_text(&mut self, address: &ScalarAddress, text: String, cx: &mut Context<Self>) {
        let value = ScalarValue::String(text);
        if !self
            .editor
            .read(cx)
            .scalar_schema(address)
            .is_some_and(|schema| schema.accepts(&value))
        {
            return;
        }
        let result = self.editor.update(cx, |editor, cx| {
            let selected = editor.select(address.item_id());
            let result = editor.edit_property(address, value);
            if selected || result.as_ref().is_ok_and(|changed| *changed) {
                cx.notify();
            }
            result
        });
        self.error = result.err().map(|error| error.to_string());
        cx.notify();
    }
}

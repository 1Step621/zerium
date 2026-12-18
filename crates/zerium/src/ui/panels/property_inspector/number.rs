use crate::ui::{
    components::input::{
        number::{
            NumberEdit, NumberValueDrag,
            value::{NumericDrag, NumericInput},
        },
        set_input_text,
    },
    panels::{property_input::numeric_text, property_inspector::*},
};

pub(super) struct PropertyValueDrag {
    input: gpui::WeakEntity<InputState>,
    adjustment: NumericDrag,
    number: NumericInput,
    min: f64,
    max: f64,
    edit: ValueEdit,
}

impl PropertyInspector {
    pub(super) fn edit_number(
        &mut self,
        target: &ControlId,
        spec: &NumericInputSpec,
        input: &Entity<InputState>,
        event: NumberEdit<'_>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = match target {
            ControlId::Property(address) => self.value_at_playhead(address, cx),
            id @ ControlId::AnimationStop { .. } => self.animation_stop_value(id, cx),
        };
        let value = match event {
            NumberEdit::Change => {
                let Some(value) = spec.number.parse(&input.read(cx).value()) else {
                    return;
                };
                value.clamp(spec.min, spec.max)
            }
            NumberEdit::Step(event) => {
                let start = spec
                    .number
                    .parse(&input.read(cx).value())
                    .or_else(|| current.as_ref()?.as_number())
                    .unwrap_or(spec.min);
                spec.stepped_value(start, event)
            }
            NumberEdit::Commit => {
                // A drag may take focus from this field. Its own mouse-up
                // closes history; text edits close on Enter or blur.
                if self.number_drag.is_none() {
                    self.editor
                        .update(cx, |editor, _| editor.finish_history_group());
                }
                if let Some(text) = current.as_ref().and_then(numeric_text) {
                    set_input_text(input, text, window, cx);
                }
                return;
            }
        };
        let Some(value) =
            current.and_then(|_| ScalarPropertyType::from(spec.number).value_from_number(value))
        else {
            return;
        };
        match target {
            ControlId::Property(address) => self.set_scalar(address, value, cx),
            id @ ControlId::AnimationStop { .. } => self.set_animation_stop_value(id, value, cx),
        };
    }

    pub(super) fn begin_number_drag(
        &mut self,
        edit_target: ValueEditTarget,
        spec: &NumericInputSpec,
        input: &Entity<InputState>,
        start_x: f32,
        cx: &mut Context<Self>,
    ) {
        if self.inspector_item_id(cx) != Some(edit_target.address().item_id()) {
            return;
        }
        self.finish_number_drag(cx);
        let Some(edit) = self.editor.update(cx, |editor, _| {
            editor.finish_history_group();
            editor.begin_value_edit(vec![edit_target])
        }) else {
            return;
        };
        let start_value = spec
            .number
            .parse(&input.read(cx).value())
            .or_else(|| edit.value(self.editor.read(cx), 0)?.as_number())
            .unwrap_or(spec.min);
        self.number_drag = Some(PropertyValueDrag {
            input: input.downgrade(),
            adjustment: NumericDrag::new(start_x, start_value, spec.step, spec.drag_sensitivity()),
            number: spec.number,
            min: spec.min,
            max: spec.max,
            edit,
        });
    }

    pub(super) fn move_number_drag(
        &mut self,
        event: &DragMoveEvent<NumberValueDrag>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(input_id) = event.drag(cx).input_for(cx) else {
            return;
        };
        if event.event.pressed_button != Some(MouseButton::Left) {
            self.finish_number_drag(cx);
            return;
        }
        let Some(origin) = &mut self.number_drag else {
            return;
        };
        let Some(input) = origin.input.upgrade() else {
            self.finish_number_drag(cx);
            return;
        };
        if input.entity_id() != input_id {
            return;
        }
        self.focus_handle.focus(window, cx);
        cx.set_active_drag_cursor_style(CursorStyle::ResizeLeftRight, window);
        let value = origin
            .adjustment
            .value_at(&event.event)
            .clamp(origin.min, origin.max);
        let Some(updated) = ScalarPropertyType::from(origin.number).value_from_number(value) else {
            return;
        };
        if self
            .editor
            .try_update_if_changed(cx, |editor| {
                editor.update_value_edit(&mut origin.edit, &[updated])
            })
            .is_err()
        {
            self.finish_number_drag(cx);
            return;
        }
        if let Some(value) = origin.edit.value(self.editor.read(cx), 0) {
            set_input_text(&input, numeric_text(value).unwrap_or_default(), window, cx);
        }
    }

    pub(in crate::ui) fn finish_number_drag(&mut self, cx: &mut Context<Self>) {
        if let Some(drag) = self.number_drag.take()
            && drag.edit.is_current(self.editor.read(cx))
        {
            self.editor
                .update(cx, |editor, _| editor.finish_history_group());
        }
    }
}

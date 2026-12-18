pub(crate) mod settings;
pub(crate) mod value;
use std::rc::Rc;

use ::ui::input::{InputEvent, InputState, NumberInput, NumberInputEvent};
use gpui::{
    Context, Empty, Entity, EntityId, MouseButton, Render, Subscription, Window, div, prelude::*,
};

use crate::ui::components::{
    input::{TextInput, TextOptions},
    operation_hints::{Hint, OperationHintExt as _},
};

pub(crate) enum NumberEdit<'a> {
    Change,
    Step(&'a NumberInputEvent),
    Commit,
}

pub(crate) fn number_input_view<T: 'static>(
    id: impl Into<gpui::ElementId>,
    owner: &Entity<T>,
    value: String,
    edit: impl Fn(&mut T, &Entity<InputState>, NumberEdit<'_>, &mut Window, &mut Context<T>) + 'static,
    draw: impl FnOnce(&Entity<InputState>) -> gpui::AnyElement + 'static,
) -> gpui::AnyElement {
    TextInput::view_with_subscriptions(
        id,
        owner,
        value,
        TextOptions::default(),
        move |input, window, cx| subscribe_number_input(input, window, cx, edit),
        draw,
    )
}

/// The owner parses text using the type and precision of the target.
fn subscribe_number_input<T: 'static>(
    input: &Entity<InputState>,
    window: &mut Window,
    cx: &mut Context<T>,
    apply: impl Fn(&mut T, &Entity<InputState>, NumberEdit<'_>, &mut Window, &mut Context<T>) + 'static,
) -> Vec<Subscription> {
    let apply = Rc::new(apply);
    let text_apply = apply.clone();
    vec![
        cx.subscribe_in(input, window, move |this, input, event, window, cx| {
            let edit = match event {
                InputEvent::Change => NumberEdit::Change,
                InputEvent::Blur | InputEvent::PressEnter { .. } => NumberEdit::Commit,
                _ => return,
            };
            text_apply(this, input, edit, window, cx);
        }),
        cx.subscribe_in(
            input,
            window,
            move |this, input, event: &NumberInputEvent, window, cx| {
                apply(this, input, NumberEdit::Step(event), window, cx);
            },
        ),
    ]
}

#[derive(Clone)]
pub(crate) struct NumberValueDrag {
    owner_id: EntityId,
    input_id: EntityId,
}

impl NumberValueDrag {
    pub(crate) fn input_for<T: 'static>(&self, cx: &Context<T>) -> Option<EntityId> {
        (self.owner_id == cx.entity_id()).then_some(self.input_id)
    }
}

impl Render for NumberValueDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

pub(crate) fn number_input_drag<T: 'static>(
    owner: &Entity<T>,
    input: &Entity<InputState>,
    value_input: NumberInput,
    disabled: bool,
    prepare: impl Fn(&mut T, f32, &mut Context<T>) + 'static,
    hint: Option<Hint>,
) -> gpui::AnyElement {
    let drag = NumberValueDrag {
        owner_id: owner.entity_id(),
        input_id: input.entity_id(),
    };
    let owner = owner.clone();
    let input = input.clone();
    div()
        .id(("number-value-drag", input.entity_id()))
        .w_0()
        .min_w_0()
        .flex_1()
        .flex()
        .when(!disabled, |this| {
            this.on_drag(drag, move |drag, _, window, cx| {
                cx.stop_propagation();
                if window.pressed_mouse_button() == Some(MouseButton::Left) {
                    let start_x = f32::from(window.mouse_position().x);
                    owner.update(cx, |this, cx| prepare(this, start_x, cx));
                }
                input.update(cx, |input, cx| input.unselect(window, cx));
                cx.new(|_| drag.clone())
            })
        })
        .child(value_input)
        .operation_hints(if disabled { None } else { hint })
        .into_any_element()
}

pub(crate) fn number_drag_hint() -> Hint {
    Hint::gesture(
        rust_i18n::t!("hints.drag").to_string(),
        rust_i18n::t!("hints.fine_adjustment").to_string(),
        gpui::Modifiers::shift(),
    )
}

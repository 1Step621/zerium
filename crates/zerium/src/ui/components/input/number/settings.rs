use ::ui::{
    Sizable as _,
    input::{InputState, NumberInput, NumberInputEvent},
};
use gpui::{
    App, Context, DragMoveEvent, Entity, MouseButton, Render, SharedString, Subscription, Window,
    div, prelude::*,
};

use crate::ui::components::{
    MouseReleaseExt as _,
    input::number::{
        NumberValueDrag, number_drag_hint, number_input_drag,
        value::{NumericDrag, NumericInput, snap_to_step},
    },
};

/// A local numeric input for forms that apply changes on confirmation.
pub(crate) struct SettingsNumberInput {
    input: Entity<InputState>,
    number: NumericInput,
    step: f64,
    suffix: String,
    bounds: (f64, f64),
    drag: Option<NumericDrag>,
    _subscription: Subscription,
}

impl SettingsNumberInput {
    pub(crate) fn new(
        value: impl Into<SharedString>,
        number: NumericInput,
        step: f64,
        suffix: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).default_value(value));
        let subscription = cx.subscribe_in(
            &input,
            window,
            |this: &mut Self, input, event: &NumberInputEvent, window, cx| {
                let Some(value) = this.number.parse(&input.read(cx).value()) else {
                    return;
                };
                let delta = this.number.step_delta(1., event) * this.step;
                this.set_number(value + delta, window, cx);
            },
        );
        Self {
            input,
            number,
            step,
            suffix: suffix.to_owned(),
            bounds: number.bounds(),
            drag: None,
            _subscription: subscription,
        }
    }

    /// Constrain drag and step gestures while allowing unfinished keyboard input.
    pub(crate) fn with_bounds(mut self, min: f64, max: f64) -> Self {
        self.bounds = (min, max);
        self
    }

    pub(crate) fn input(&self) -> Entity<InputState> {
        self.input.clone()
    }

    pub(crate) fn value(&self, cx: &App) -> SharedString {
        self.input.read(cx).value()
    }

    fn set_number(&mut self, value: f64, window: &mut Window, cx: &mut Context<Self>) {
        let (min, max) = self.bounds;
        let value = match self.number {
            NumericInput::F32 | NumericInput::F64 => value,
            NumericInput::I32 | NumericInput::U32 => snap_to_step(value, self.step),
        };
        let Some(text) = self
            .number
            .normalize(value.clamp(min, max))
            .map(|value| self.number.format(value))
        else {
            return;
        };
        // A gesture is a user edit. Linked inputs listen for the same change
        // event as typing and update their dependent value silently.
        self.input
            .update(cx, |input, cx| input.set_value(text, window, cx));
    }

    fn move_number(
        &mut self,
        event: &DragMoveEvent<NumberValueDrag>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.drag(cx).input_for(cx).is_none() {
            return;
        }
        if event.event.pressed_button != Some(MouseButton::Left) {
            self.drag = None;
            return;
        }
        let Some(drag) = &self.drag else {
            return;
        };
        let value = drag.value_at(&event.event);
        cx.set_active_drag_cursor_style(gpui::CursorStyle::ResizeLeftRight, window);
        self.set_number(value, window, cx);
    }
}

impl Render for SettingsNumberInput {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("settings-number-input")
            .w_full()
            .min_w_0()
            .flex()
            .on_drag_move(cx.listener(Self::move_number))
            .on_left_release(cx, |this, _| this.drag = None)
            .child(number_input_drag(
                &cx.entity(),
                &self.input,
                NumberInput::new(&self.input)
                    .small()
                    .w_full()
                    .when(!self.suffix.is_empty(), |input| {
                        input.suffix(div().child(self.suffix.clone()))
                    }),
                false,
                |this, start_x, cx| {
                    let step = this.step;
                    this.drag = this
                        .number
                        .parse(&this.input.read(cx).value())
                        .map(|value| NumericDrag::new(start_x, value, step, step));
                },
                Some(number_drag_hint()),
            ))
    }
}

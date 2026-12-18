//! Integer controls share one edit from the first input to commit or release.
use std::num::NonZeroU32;

use ::ui::input::{InputState, NumberInput, NumberInputEvent, StepAction};
use gpui::{AnyElement, DragMoveEvent, WeakEntity};

use super::*;
use crate::{
    app::project::TimelineEditorEntityExt as _,
    ui::components::input::{
        number::{
            NumberEdit, NumberValueDrag, number_drag_hint, number_input_drag, number_input_view,
            value::NumericInput,
        },
        set_input_text,
    },
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum CurveField {
    Period(ScalarAddress),
    Phase(ScalarAddress),
    Steps(SegmentIdentity),
}

impl CurveField {
    fn address(&self) -> &ScalarAddress {
        match self {
            Self::Period(address) | Self::Phase(address) => address,
            Self::Steps(segment) => &segment.address,
        }
    }

    fn value(&self, editor: &TimelineEditor, selection: &AnimationSelection) -> Option<i128> {
        let address = self.address();
        if selection.address() != Some(address) {
            return None;
        }
        let track = editor.animation_track(address)?;
        let repeat = track.repeat();
        match self {
            Self::Period(_) if repeat.mode() != RepeatMode::None => Some(repeat.period().get()),
            Self::Phase(_) if repeat.mode() != RepeatMode::None => Some(repeat.phase().get()),
            Self::Steps(target) => {
                let index = target.source_segment;
                if selection.focused_segment(editor) != Some(index)
                    || [
                        track.stops().get(index)?.frame(),
                        track.stops().get(index + 1)?.frame(),
                    ] != target.source_frames
                {
                    return None;
                }
                match track.segment_interpolation(index)? {
                    SegmentInterpolation::Steps { count } => Some(i128::from(count.get())),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    fn parse(&self, text: &str) -> Option<i128> {
        if matches!(self, Self::Steps(_)) {
            return NumericInput::U32.parse(text).map(|value| value as i128);
        }
        let text = text.trim();
        // Parse whole frames exactly, while still accepting decimal input.
        text.parse::<i128>().ok().or_else(|| {
            let value = text.parse::<f64>().ok()?;
            value.is_finite().then(|| value.round() as i128)
        })
    }
}

pub(super) struct CurveNumberEdit {
    input: WeakEntity<InputState>,
    field: CurveField,
    edit: AnimationTrackEdit,
    origin: Option<(f32, i128)>,
}

impl CurveNumberEdit {
    pub(super) fn is_current(&self, editor: &TimelineEditor) -> bool {
        self.edit.is_current(editor) && self.input.upgrade().is_some()
    }

    pub(super) fn is_dragging(&self) -> bool {
        self.origin.is_some()
    }

    fn apply(&mut self, editor: &mut TimelineEditor, value: i128) -> bool {
        let initial = self.edit.initial_repeat();
        let repeat = match &self.field {
            CurveField::Period(_) => {
                AnimationRepeat::new(initial.mode(), Frame::new(value), initial.phase())
            }
            CurveField::Phase(_) => AnimationRepeat::new(
                initial.mode(),
                initial.period(),
                Frame::new(value).clamp(Frame::ZERO, Frame::MAX_POSITION),
            ),
            CurveField::Steps(target) => {
                let count = NonZeroU32::new(value.clamp(1, i128::from(u32::MAX)) as u32).unwrap();
                return editor.set_animation_interpolation(
                    &mut self.edit,
                    target.source_segment,
                    SegmentInterpolation::Steps { count },
                );
            }
        };
        editor.set_animation_repeat(&mut self.edit, repeat)
    }
}

impl AnimationCurveEditor {
    fn begin_number_edit(
        &mut self,
        field: &CurveField,
        input: &Entity<InputState>,
        start_x: Option<f32>,
        cx: &mut Context<Self>,
    ) -> Option<i128> {
        let editor = self.editor.read(cx);
        let current = field.value(editor, self.selection.read(cx))?;
        if start_x.is_some()
            || !self.number_edit.as_ref().is_some_and(|state| {
                state.input.entity_id() == input.entity_id() && state.is_current(editor)
            })
        {
            let edit = editor.begin_animation_track_edit(field.address())?;
            self.end_pointer_drag(cx);
            self.number_edit = Some(CurveNumberEdit {
                input: input.downgrade(),
                field: field.clone(),
                edit,
                origin: start_x.map(|x| (x, current)),
            });
        }
        Some(current)
    }

    fn edit_number(
        &mut self,
        field: &CurveField,
        input: &Entity<InputState>,
        event: NumberEdit<'_>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let matches_input = |state: &CurveNumberEdit| state.input.entity_id() == input.entity_id();
        if self
            .number_edit
            .as_ref()
            .is_some_and(|state| state.is_dragging() && matches_input(state))
        {
            // Moving focus from the text field to a drag can blur it.
            return;
        }
        if !matches!(event, NumberEdit::Commit) {
            let Some(current) = self.begin_number_edit(field, input, None, cx) else {
                return;
            };
            let Some(state) = &mut self.number_edit else {
                return;
            };
            let value = if let NumberEdit::Step(NumberInputEvent::Step { action, .. }) = event {
                let step = if matches!(field, CurveField::Period(_))
                    && state.edit.initial_repeat().mode() == RepeatMode::PingPong
                {
                    2
                } else {
                    1
                };
                match action {
                    StepAction::Increment => current + step,
                    StepAction::Decrement => current - step,
                }
            } else {
                let Some(value) = field.parse(&input.read(cx).value()) else {
                    return;
                };
                value
            };
            self.editor
                .update_if_changed(cx, |editor| state.apply(editor, value));
            if matches!(event, NumberEdit::Change) {
                return;
            }
        }
        // A +/- click can arrive without a focused text field or a later blur.
        self.number_edit.take_if(|state| matches_input(state));
        if let Some(value) = field.value(self.editor.read(cx), self.selection.read(cx)) {
            set_input_text(input, value.to_string(), window, cx);
        }
    }

    pub(super) fn move_number(
        &mut self,
        event: &DragMoveEvent<NumberValueDrag>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = event.drag(cx);
        let Some(state) = &mut self.number_edit else {
            return;
        };
        let Some((start_x, initial)) = state.origin else {
            return;
        };
        if target.input_for(cx) != Some(state.input.entity_id()) {
            return;
        }
        if event.event.pressed_button != Some(MouseButton::Left)
            || state
                .field
                .value(self.editor.read(cx), self.selection.read(cx))
                .is_none()
        {
            self.end_pointer_drag(cx);
            return;
        }
        self.focus_handle.focus(window, cx);
        cx.set_active_drag_cursor_style(gpui::CursorStyle::ResizeLeftRight, window);
        let delta = f64::from(f32::from(event.event.position.x) - start_x);
        let scale = if event.event.modifiers.shift { 0.1 } else { 1. };
        let value = initial.saturating_add((delta * scale).round() as i128);
        self.editor
            .update_if_changed(cx, |editor| state.apply(editor, value));
    }

    pub(super) fn curve_number(
        &self,
        field: CurveField,
        value: i128,
        cx: &Context<Self>,
    ) -> AnyElement {
        let owner = cx.entity();
        let drag_field = field.clone();
        // Keep partially typed values visible until commit, even if the model
        // normalizes them (for example, an odd ping-pong period).
        let text = self
            .number_edit
            .as_ref()
            .filter(|state| state.field == field && !state.is_dragging())
            .and_then(|state| state.input.upgrade())
            .map_or_else(
                || value.to_string(),
                |input| input.read(cx).value().to_string(),
            );
        number_input_view(
            gpui::SharedString::from(format!("curve-{field:?}")),
            &cx.entity(),
            text,
            move |this, input, event, window, cx| {
                this.edit_number(&field, input, event, window, cx)
            },
            move |input| {
                let mut control = NumberInput::new(input).small().min_w_0();
                if !matches!(drag_field, CurveField::Steps(_)) {
                    control = control.suffix(div().child("F"));
                }
                let drag_input = input.clone();
                number_input_drag(
                    &owner,
                    input,
                    control,
                    false,
                    move |this, x, cx| {
                        this.begin_number_edit(&drag_field, &drag_input, Some(x), cx);
                    },
                    Some(number_drag_hint()),
                )
            },
        )
    }
}

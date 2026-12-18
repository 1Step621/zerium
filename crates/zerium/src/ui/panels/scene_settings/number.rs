//! Numeric argument drafts, normalization, and pointer adjustments.
use zerium_core::project::{SceneArgument, SceneArgumentNumericSettings};

use crate::{
    app::project::TimelineEditorEntityExt as _,
    ui::{
        components::input::{number::value::range_drag_sensitivity, set_input_text},
        panels::scene_settings::*,
    },
};

struct NumericArgument {
    number: NumericInput,
    default_input: Entity<InputState>,
    minimum_input: Option<Entity<InputState>>,
    maximum_input: Option<Entity<InputState>>,
    values: NumericSettingDraft,
}

impl NumericArgument {
    fn input(&self, setting: NumericSetting) -> Option<&Entity<InputState>> {
        match setting {
            NumericSetting::Default => Some(&self.default_input),
            NumericSetting::Min => self.minimum_input.as_ref(),
            NumericSetting::Max => self.maximum_input.as_ref(),
        }
    }
}

impl SceneSettings {
    fn read_numeric_argument(&self, argument_id: &str, cx: &App) -> Option<NumericArgument> {
        let editor = self.editor.read(cx);
        let definition = editor.active_scene().argument(argument_id)?;
        let number = NumericInput::try_from(&definition.scalar().ty()).ok()?;
        let input = |setting| {
            self.numeric_inputs
                .get(&ControlId::ArgumentSetting {
                    argument_id: argument_id.to_owned(),
                    setting,
                })
                .and_then(gpui::WeakEntity::upgrade)
        };
        let mut argument = NumericArgument {
            number,
            default_input: input(NumericSetting::Default)?,
            minimum_input: input(NumericSetting::Min),
            maximum_input: input(NumericSetting::Max),
            values: NumericSettingDraft::for_argument(definition)?,
        };
        let text = |setting| {
            argument
                .input(setting)
                .map(|input| input.read(cx).value())
                .unwrap_or_else(|| argument.values.formatted(&number, setting).into())
        };
        argument.values = NumericSettingDraft::parse(
            &number,
            &text(NumericSetting::Default),
            &text(NumericSetting::Min),
            &text(NumericSetting::Max),
        )?;
        Some(argument)
    }

    fn commit_numeric_argument(
        &mut self,
        argument_id: &str,
        argument: NumericArgument,
        changed: NumericSetting,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(values) = argument.values.normalize(&argument.number, changed) else {
            return;
        };
        let Some(settings) = values.to_domain(&argument.number) else {
            return;
        };
        let gesture = self
            .number_drag
            .as_mut()
            .filter(|origin| origin.argument_id == argument_id && origin.setting == changed);
        let changed = self.editor.update_if_changed(cx, |editor| {
            if let Some(origin) = gesture {
                editor.edit_gesture(&mut origin.session, |editor| {
                    editor.update_scene_argument_numeric_settings(argument_id, settings);
                })
            } else {
                editor.update_scene_argument_numeric_settings(argument_id, settings)
            }
        });
        if changed {
            for setting in NumericSetting::ALL {
                if let Some(input) = argument.input(setting) {
                    set_input_text(
                        input,
                        values.formatted(&argument.number, setting),
                        window,
                        cx,
                    );
                }
            }
        }
    }

    pub(super) fn apply_scene_argument_settings(
        &mut self,
        argument_id: &str,
        changed: NumericSetting,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(argument) = self.read_numeric_argument(argument_id, cx) {
            self.commit_numeric_argument(argument_id, argument, changed, window, cx);
        }
    }

    pub(super) fn step_scene_argument_setting(
        &mut self,
        argument_id: &str,
        setting: NumericSetting,
        event: &NumberInputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(mut argument) = self.read_numeric_argument(argument_id, cx) else {
            return;
        };
        let value = argument.values.value(setting) + argument.number.step_delta(1., event);
        argument.values.set(setting, value);
        self.commit_numeric_argument(argument_id, argument, setting, window, cx);
    }
}

pub(super) struct NumberDragOrigin {
    pub(super) session: zerium_core::project::EditSession,
    argument_id: String,
    setting: NumericSetting,
    input_id: gpui::EntityId,
    adjustment: NumericDrag,
}

impl SceneSettings {
    pub(super) fn prepare_scene_argument_value_drag(
        &mut self,
        argument_id: &str,
        setting: NumericSetting,
        start_x: f32,
        cx: &mut Context<Self>,
    ) {
        let Some(argument) = self.read_numeric_argument(argument_id, cx) else {
            return;
        };
        let (min, max) = argument.values.bounds(&argument.number);
        if min > max {
            return;
        }
        let step = argument.number.step(1.);
        let Some(input) = argument.input(setting) else {
            return;
        };
        let input_id = input.entity_id();
        self.editor
            .update(cx, |editor, _| editor.finish_history_group());
        self.number_drag = Some(NumberDragOrigin {
            session: self.editor.read(cx).begin_edit_gesture(),
            argument_id: argument_id.to_owned(),
            setting,
            input_id,
            // Bounds themselves remain draggable when the range is zero.
            adjustment: NumericDrag::new(
                start_x,
                argument.values.value(setting),
                step,
                range_drag_sensitivity(min, max, step).max(step * 0.1),
            ),
        });
    }

    pub(super) fn handle_number_drag(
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
        let Some(origin) = self
            .number_drag
            .as_ref()
            .filter(|origin| origin.input_id == input_id)
        else {
            return;
        };
        let Some(mut argument) = self.read_numeric_argument(&origin.argument_id, cx) else {
            return;
        };
        self.focus_handle.focus(window, cx);
        cx.set_active_drag_cursor_style(CursorStyle::ResizeLeftRight, window);
        let value = origin.adjustment.value_at(&event.event);
        let argument_id = origin.argument_id.clone();
        let setting = origin.setting;
        argument.values.set(setting, value);
        self.commit_numeric_argument(&argument_id, argument, setting, window, cx);
    }

    pub(in crate::ui) fn finish_number_drag(&mut self, cx: &mut Context<Self>) {
        if let Some(drag) = self.number_drag.take()
            && drag.session.is_current(self.editor.read(cx))
        {
            self.editor
                .update(cx, |editor, _| editor.finish_history_group());
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum NumericSetting {
    Default,
    Min,
    Max,
}

impl NumericSetting {
    pub(super) const ALL: [Self; 3] = [Self::Default, Self::Min, Self::Max];

    pub(super) fn visible(is_main_scene: bool) -> &'static [Self] {
        if is_main_scene {
            &[Self::Default]
        } else {
            &Self::ALL
        }
    }

    pub(super) fn placeholder(self) -> String {
        match self {
            Self::Default => String::new(),
            Self::Min => t!("args.no_minimum").to_string(),
            Self::Max => t!("args.no_maximum").to_string(),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct NumericSettingDraft {
    default: f64,
    min: Option<f64>,
    max: Option<f64>,
}

impl NumericSettingDraft {
    pub(super) fn for_argument(argument: &SceneArgument) -> Option<Self> {
        let scalar = argument.scalar();
        let default = scalar.default_value();
        let constraints = argument.limits();
        let (min, max) = constraints.bounds(&scalar.ty())?;
        Some(Self {
            default: default.as_number()?,
            min: constraints.min.map(|_| min),
            max: constraints.max.map(|_| max),
        })
    }

    fn parse(number: &NumericInput, default: &str, min: &str, max: &str) -> Option<Self> {
        let bound = |text: &str| {
            if text.trim().is_empty() {
                Some(None)
            } else {
                number.parse(text).map(Some)
            }
        };
        Some(Self {
            default: number.parse(default)?,
            min: bound(min)?,
            max: bound(max)?,
        })
    }

    fn value(self, setting: NumericSetting) -> f64 {
        match setting {
            NumericSetting::Default => self.default,
            NumericSetting::Min => self.min.unwrap_or(self.default),
            NumericSetting::Max => self.max.unwrap_or(self.default),
        }
    }

    fn set(&mut self, setting: NumericSetting, value: f64) {
        match setting {
            NumericSetting::Default => self.default = value,
            NumericSetting::Min => self.min = Some(value),
            NumericSetting::Max => self.max = Some(value),
        }
    }

    fn bounds(self, number: &NumericInput) -> (f64, f64) {
        let (lower, upper) = number.bounds();
        (self.min.unwrap_or(lower), self.max.unwrap_or(upper))
    }

    fn normalize(mut self, number: &NumericInput, changed: NumericSetting) -> Option<Self> {
        // Convert adjustments at the input's precision before comparing dependent fields.
        let (lower, upper) = number.bounds();
        let constrain = |value: f64| {
            value.is_finite().then_some(())?;
            number.normalize(value.clamp(lower, upper))
        };
        self.default = constrain(self.default)?;
        let optional = |value| match value {
            Some(value) => constrain(value).map(Some),
            None => Some(None),
        };
        self.min = optional(self.min)?;
        self.max = optional(self.max)?;

        let (min, max) = self.bounds(number);
        if min > max {
            match changed {
                NumericSetting::Min => self.min = Some(max),
                NumericSetting::Max => self.max = Some(min),
                NumericSetting::Default => return None,
            }
        }
        Some(self)
    }

    fn to_domain(self, number: &NumericInput) -> Option<SceneArgumentNumericSettings> {
        let scalar = zerium_core::property::ScalarPropertyType::from(*number);
        let default = scalar.value_from_number(self.default)?;
        let min = match self.min {
            Some(value) => Some(scalar.value_from_number(value)?),
            None => None,
        };
        let max = match self.max {
            Some(value) => Some(scalar.value_from_number(value)?),
            None => None,
        };
        SceneArgumentNumericSettings::from_values(default, min, max)
    }

    pub(super) fn formatted(self, number: &NumericInput, setting: NumericSetting) -> String {
        let value = match setting {
            NumericSetting::Default => Some(self.default),
            NumericSetting::Min => self.min,
            NumericSetting::Max => self.max,
        };
        value.map(|value| number.format(value)).unwrap_or_default()
    }
}

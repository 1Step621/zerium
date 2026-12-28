//! Scene-variable text edits and calculation input changes.
use crate::{app::project::TimelineEditorEntityExt as _, ui::panels::scene_settings::*};
use zerium_core::property::ScalarPropertyType;

impl SceneSettings {
    pub(super) fn edit_calculation_inputs(
        &mut self,
        id: &str,
        edit: impl FnOnce(&mut Vec<SceneCalculationInput>),
        cx: &mut Context<Self>,
    ) {
        let Some(mut inputs) = self
            .editor
            .read(cx)
            .active_scene()
            .variable(id)
            .and_then(|variable| variable.calculation())
            .map(|calculation| calculation.inputs.clone())
        else {
            return;
        };
        edit(&mut inputs);
        let result = self.editor.try_update_if_changed(cx, |editor| {
            editor.update_scene_calculation_inputs(id, inputs)
        });
        if let Err(error) = result {
            self.notifications.update(cx, |notifications, cx| {
                notifications.push(t!("calc.edit_failed", error = error).to_string(), cx);
            });
        }
    }

    pub(super) fn add_calculation_input(
        &mut self,
        id: &str,
        source_id: &str,
        cx: &mut Context<Self>,
    ) {
        self.edit_calculation_inputs(
            id,
            |inputs| {
                let name = (1..)
                    .map(|ordinal| format!("input_{ordinal}"))
                    .find(|name| !inputs.iter().any(|input| input.name == *name))
                    .expect("input alias available");
                inputs.push(SceneCalculationInput {
                    name,
                    variable_id: source_id.to_owned(),
                });
            },
            cx,
        );
    }

    pub(super) fn apply_text_input(
        &mut self,
        key: &ControlId,
        input: &Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let value = input.read(cx).value().to_string();
        match key {
            ControlId::ArgumentSetting {
                argument_id,
                setting,
            } => {
                self.apply_scene_argument_settings(argument_id, *setting, window, cx);
            }
            ControlId::CalculationInputName {
                variable_id,
                input_name,
            } => {
                self.edit_calculation_inputs(
                    variable_id,
                    |inputs| {
                        if let Some(input) =
                            inputs.iter_mut().find(|input| input.name == *input_name)
                        {
                            input.name = value;
                        }
                    },
                    cx,
                );
            }
            ControlId::Name => {
                self.editor.update_if_changed(cx, |editor| {
                    editor.rename_scene(editor.active_scene_id(), value)
                });
            }
            ControlId::CalculationScript(id) => {
                self.editor.update_if_changed(cx, |editor| {
                    editor.update_scene_calculation_script(id, value)
                });
            }
            ControlId::VariableName(id) => {
                self.editor
                    .update_if_changed(cx, |editor| editor.rename_scene_variable(id, &value));
            }
            ControlId::ArgumentDefault(id) => {
                self.editor.update_if_changed(cx, |editor| {
                    let Some(argument) = editor.active_scene().argument(id) else {
                        return false;
                    };
                    let value = match argument.scalar().ty() {
                        ScalarPropertyType::Path => ScalarValue::Path(value),
                        ScalarPropertyType::String => ScalarValue::String(value),
                        _ => return false,
                    };
                    editor.update_scene_argument_default(id, value) == Ok(true)
                });
            }
        }
    }
}

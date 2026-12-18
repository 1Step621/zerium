use crate::{
    plugin::script::Script,
    project::{
        SceneCalculation, SceneCalculationInput, SceneValidationError, SceneVariablePreset,
        TimelineEditor,
        editing::history::{EditImpact, HistoryKey},
    },
};

impl TimelineEditor {
    pub fn create_scene_calculation(
        &mut self,
        preset: SceneVariablePreset,
        label: impl FnMut(u64) -> String,
    ) -> Option<String> {
        let source = match preset {
            SceneVariablePreset::Number => "0.0",
            SceneVariablePreset::SignedInteger | SceneVariablePreset::UnsignedInteger => "0",
            SceneVariablePreset::Boolean => "false",
            SceneVariablePreset::Text => "\"\"",
            SceneVariablePreset::Color => "rgba(0.0, 0.0, 0.0, 1.0)",
            SceneVariablePreset::File => return None,
        };
        self.create_scene_variable(
            preset,
            label,
            Some(SceneCalculation {
                inputs: Vec::new(),
                script: Script::new(source),
            }),
        )
    }

    pub fn update_scene_calculation_script(&mut self, id: &str, source: String) -> bool {
        self.edit_project_if_changed(
            EditImpact::Values,
            Some(HistoryKey::SceneCalculationCode(id.to_owned())),
            |editor| {
                let Some(calculation) = editor
                    .active_scene_mut()
                    .variable_mut(id)
                    .and_then(|variable| variable.calculation_mut())
                else {
                    return false;
                };
                if calculation.script.source() == source {
                    return false;
                }
                calculation.script = Script::new(source);
                true
            },
        )
    }

    pub fn update_scene_calculation_inputs(
        &mut self,
        id: &str,
        inputs: Vec<SceneCalculationInput>,
    ) -> Result<bool, SceneValidationError> {
        let mut candidate = self.active_scene().clone();
        let calculation = candidate
            .variable_mut(id)
            .and_then(|variable| variable.calculation_mut())
            .ok_or_else(|| SceneValidationError::CalculationNotFound {
                variable_id: id.to_owned(),
            })?;
        if calculation.inputs == inputs {
            return Ok(false);
        }
        calculation.inputs = inputs;
        candidate.validate_calculations()?;
        Ok(self.edit_project_if_changed(
            EditImpact::Values,
            Some(HistoryKey::SceneCalculationInputs(id.to_owned())),
            |editor| {
                *editor.active_scene_mut() = candidate;
                true
            },
        ))
    }
}

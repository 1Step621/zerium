use std::collections::BTreeMap;

use uuid::Uuid;

use crate::{
    project::{
        ScalarAddress, SceneArgumentNumericSettings, SceneId, SceneVariable,
        SceneVariableEditError, SceneVariablePreset, TimelineEditor, TimelineItem,
        editing::history::{EditImpact, EditOutcome, HistoryKey},
        model::document::ItemChange,
    },
    property::ScalarValue,
};

impl TimelineEditor {
    fn for_each_scene_instance_mut(
        &mut self,
        scene_id: SceneId,
        mut update: impl FnMut(&mut TimelineItem),
    ) -> Option<()> {
        for pocket in self.project_mut().pockets_mut() {
            for item in &mut pocket.items {
                if item.scene_id() == Some(scene_id) {
                    update(std::sync::Arc::make_mut(item));
                }
            }
        }
        for scene in self.project_mut().scenes_mut() {
            let changes = scene
                .items()
                .into_iter()
                .filter(|item| item.scene_id() == Some(scene_id))
                .map(|item| {
                    let mut item = item.clone();
                    update(&mut item);
                    ItemChange::Replace { item, layer: None }
                });
            let edits = scene.document().prepare_item_changes(changes).ok()?;
            if !edits.is_empty() {
                scene.document_mut().publish_item_edits(edits);
            }
        }
        Some(())
    }

    pub fn create_scene_argument(
        &mut self,
        preset: SceneVariablePreset,
        label: impl FnMut(u64) -> String,
    ) -> Option<String> {
        self.create_scene_variable(preset, label, None)
    }

    pub(crate) fn create_scene_variable(
        &mut self,
        preset: SceneVariablePreset,
        label: impl FnMut(u64) -> String,
        calculation: Option<crate::project::SceneCalculation>,
    ) -> Option<String> {
        self.edit_project_option(EditImpact::Values, None, |editor| {
            let scene = editor.active_scene_mut();
            let max_number = u64::try_from(scene.variables().len())
                .ok()?
                .checked_add(1)?;
            let label = (1..=max_number)
                .map(label)
                .map(|candidate| candidate.trim().to_owned())
                .find(|candidate| {
                    !candidate.is_empty()
                        && !scene
                            .variables()
                            .iter()
                            .any(|variable| variable.label() == candidate)
                })?;
            let variable_id = format!("variable_{}", Uuid::new_v4());
            let variable = if let Some(program) = calculation {
                SceneVariable::calculated(variable_id.clone(), label, preset.ty(), program)
            } else {
                preset.argument(variable_id.clone(), label)
            };
            let scene_id = scene.id();
            let schema = variable
                .as_argument()
                .map(|argument| argument.input_schema().clone());
            scene.add_variable(variable);
            if let Some(schema) = schema {
                editor.for_each_scene_instance_mut(scene_id, |item| {
                    item.add_scene_argument(&schema);
                })?;
            }
            Some(variable_id)
        })
    }

    pub fn rename_scene_variable(&mut self, variable_id: &str, label: &str) -> bool {
        let key = HistoryKey::SceneVariableLabel(variable_id.to_owned());
        self.edit_project_if_changed(EditImpact::Metadata, Some(key), |editor| {
            editor
                .active_scene_mut()
                .rename_variable(variable_id, label)
        })
    }

    pub fn move_scene_variable(&mut self, variable_id: &str, offset: isize) -> bool {
        self.edit_project_if_changed(EditImpact::Metadata, None, |editor| {
            editor.active_scene_mut().move_variable(variable_id, offset)
        })
    }

    pub fn update_scene_argument_numeric_settings(
        &mut self,
        argument_id: &str,
        settings: SceneArgumentNumericSettings,
    ) -> bool {
        let key = HistoryKey::SceneArgumentSettings(argument_id.to_owned());
        self.edit_project_if_changed(EditImpact::Values, Some(key), |editor| {
            editor
                .active_scene_mut()
                .variable_mut(argument_id)
                .and_then(SceneVariable::as_argument_mut)
                .is_some_and(|argument| argument.set_numeric_settings(settings))
        })
    }

    pub fn update_scene_argument_default(
        &mut self,
        argument_id: &str,
        value: ScalarValue,
    ) -> Result<bool, SceneVariableEditError> {
        let key = HistoryKey::SceneArgumentSettings(argument_id.to_owned());
        self.edit_project(EditImpact::Values, Some(key), |editor| {
            let result = editor
                .active_scene_mut()
                .variable_mut(argument_id)
                .and_then(SceneVariable::as_argument_mut)
                .ok_or(SceneVariableEditError::VariableNotFound)
                .and_then(|argument| argument.set_default(value));
            match result {
                Ok(true) => EditOutcome::Commit(result),
                Ok(false) | Err(_) => EditOutcome::Rollback(result),
            }
        })
    }

    pub fn connect_scene_variable(
        &mut self,
        variable_id: &str,
        target: &ScalarAddress,
    ) -> Result<(), SceneVariableEditError> {
        let mut edit = self
            .prepare_item_edit(target.item_id())
            .map_err(|_| SceneVariableEditError::TargetNotFound)?;
        let variable = self
            .active_scene()
            .variable(variable_id)
            .ok_or(SceneVariableEditError::VariableNotFound)?;
        edit.bind_variable(self.project.scene_definitions(), target, variable)?;
        self.commit_item_edits(None, [edit])
            .map_err(|_| SceneVariableEditError::TargetNotFound)?;
        Ok(())
    }

    pub fn disconnect_scene_variable(
        &mut self,
        variable_id: &str,
        target: &ScalarAddress,
    ) -> Result<(), SceneVariableEditError> {
        self.active_scene()
            .variable(variable_id)
            .ok_or(SceneVariableEditError::VariableNotFound)?;
        let mut edit = self
            .prepare_item_edit(target.item_id())
            .map_err(|_| SceneVariableEditError::TargetNotFound)?;
        let value = self
            .property_value_at(target, self.playhead_time())
            .ok_or(SceneVariableEditError::TargetNotFound)?;
        edit.unbind_variable(target, variable_id, value)?;
        self.commit_item_edits(None, [edit])
            .map_err(|_| SceneVariableEditError::TargetNotFound)?;
        Ok(())
    }

    pub fn remove_scene_variable(
        &mut self,
        variable_id: &str,
    ) -> Result<(), SceneVariableEditError> {
        let scene_id = self.active_scene_id();
        let mut replacements = Vec::new();
        for target in self.active_scene().binding_targets(variable_id) {
            let value = self
                .property_value_at(&target, self.playhead_time())
                .ok_or(SceneVariableEditError::TargetNotFound)?;
            replacements.push((target, value));
        }
        self.try_edit_project(EditImpact::Values, None, |editor| {
            let mut edits = BTreeMap::new();
            for (address, value) in replacements {
                editor
                    .item_edit_for(&mut edits, address.item_id())
                    .ok_or(SceneVariableEditError::TargetNotFound)?
                    .unbind_variable(&address, variable_id, value)?;
            }
            editor
                .apply_item_changes(
                    edits
                        .into_values()
                        .map(|item| ItemChange::Replace { item, layer: None }),
                )
                .map_err(|_| SceneVariableEditError::TargetNotFound)?;
            let removed = editor.active_scene_mut().remove_variable(variable_id)?;
            if removed.as_argument().is_some() {
                editor
                    .for_each_scene_instance_mut(scene_id, |item| {
                        item.remove_scene_argument(variable_id);
                    })
                    .ok_or(SceneVariableEditError::TargetNotFound)?;
            }
            Ok(())
        })
    }
}

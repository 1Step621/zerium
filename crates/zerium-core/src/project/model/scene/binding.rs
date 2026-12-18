//! Validation and lookup of connections stored on their destination scalars.
use std::collections::HashMap;

use crate::{
    project::{
        ScalarAddress, SceneDefinition, SceneValidationError, SceneVariable,
        SceneVariableEditError, TimelineItem,
        model::{
            SceneDefinitions,
            properties::{PropertyValues, contract::resolve_property_schema},
        },
    },
    property::{PropertySchema, ScalarPropertyType, ScalarSchema},
};

pub(crate) fn validate_binding(
    scenes: &SceneDefinitions,
    item: &TimelineItem,
    target: &ScalarAddress,
    ty: &ScalarPropertyType,
) -> Result<(), SceneVariableEditError> {
    let scalar = item
        .scalar(target)
        .ok_or(SceneVariableEditError::TargetNotFound)?;
    let schema = resolve_property_schema(
        scenes,
        item,
        target.effect_id(),
        target.property().property_id(),
    )
    .and_then(|schema| schema.scalar(target.coord()))
    .ok_or(SceneVariableEditError::TargetNotFound)?;
    if scalar.track().is_some() {
        return Err(SceneVariableEditError::TargetAnimated);
    }
    validate_binding_contract(schema, ty)
}

fn validate_binding_contract(
    contract: &ScalarSchema,
    ty: &ScalarPropertyType,
) -> Result<(), SceneVariableEditError> {
    if !contract.scene_bindable() {
        return Err(SceneVariableEditError::TargetNotBindable);
    }
    if &contract.ty() != ty {
        return Err(SceneVariableEditError::IncompatibleContract);
    }
    Ok(())
}

impl SceneDefinition {
    /// Clipboard links only survive when this scene has a compatible variable.
    pub(crate) fn reconcile_bindings<'a>(
        &self,
        values: &mut PropertyValues,
        schema: impl Fn(&str) -> Option<&'a PropertySchema>,
    ) {
        values.retain_bindings(|id, coord, variable| {
            self.variable(variable)
                .zip(schema(id).and_then(|schema| schema.scalar(coord)))
                .is_some_and(|(variable, contract)| {
                    validate_binding_contract(contract, &variable.ty()).is_ok()
                })
        });
    }

    pub(crate) fn validate_bindings(
        &self,
        scenes: &SceneDefinitions,
    ) -> Result<(), SceneValidationError> {
        for item in self.items() {
            for (address, variable_id) in item.bindings() {
                let validation = self
                    .variable(variable_id)
                    .ok_or(SceneVariableEditError::VariableNotFound)
                    .and_then(|variable| validate_binding(scenes, item, &address, &variable.ty()));
                validation.map_err(|source| SceneValidationError::InvalidBinding {
                    variable_id: variable_id.to_owned(),
                    address,
                    source,
                })?;
            }
        }
        Ok(())
    }

    pub(crate) fn binding_for(&self, address: &ScalarAddress) -> Option<&SceneVariable> {
        self.variable(
            self.document()
                .item(address.item_id())?
                .scalar(address)?
                .variable_id()?,
        )
    }

    pub(crate) fn binding_targets(&self, variable_id: &str) -> Vec<ScalarAddress> {
        let mut targets = Vec::new();
        for item in self.items() {
            for (address, id) in item.bindings() {
                if id == variable_id {
                    targets.push(address);
                }
            }
        }
        targets
    }

    pub(crate) fn binding_counts(&self) -> HashMap<&str, usize> {
        let mut counts = HashMap::new();
        for item in self.items() {
            for (_, id) in item.bindings() {
                *counts.entry(id).or_default() += 1;
            }
        }
        counts
    }
}

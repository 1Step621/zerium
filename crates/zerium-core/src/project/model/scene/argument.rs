//! Scene inputs retain authored values. Bounds apply only to the sampled output.
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{
    project::{SceneValidationError, SceneVariableEditError},
    property::{
        PropertyConstraints, PropertySchema, ScalarPropertyType, ScalarSchema, ScalarValue,
    },
};

#[derive(Clone, Debug, PartialEq)]
pub struct SceneArgumentNumericSettings {
    default: ScalarValue,
    constraints: PropertyConstraints,
}

impl SceneArgumentNumericSettings {
    /// Validate typed defaults and evaluation bounds without changing the default.
    /// Bounds may exclude it; consumers apply them when evaluating an argument.
    pub fn from_values(
        default: ScalarValue,
        min: Option<ScalarValue>,
        max: Option<ScalarValue>,
    ) -> Option<Self> {
        let ty = match &default {
            ScalarValue::F64(_) => ScalarPropertyType::F64,
            ScalarValue::F32(_) => ScalarPropertyType::F32,
            ScalarValue::I32(_) => ScalarPropertyType::I32,
            ScalarValue::U32(_) => ScalarPropertyType::U32,
            _ => return None,
        };
        if !ty.allows(&default)
            || min.as_ref().is_some_and(|value| !ty.allows(value))
            || max.as_ref().is_some_and(|value| !ty.allows(value))
        {
            return None;
        }
        let constraints = PropertyConstraints {
            min: min.as_ref().and_then(ScalarValue::as_number),
            max: max.as_ref().and_then(ScalarValue::as_number),
        };
        constraints.bounds(&ty).is_some().then_some(Self {
            default,
            constraints,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SceneArgument {
    #[serde(rename = "schema", deserialize_with = "deserialize_input")]
    input: PropertySchema,
    limits: PropertyConstraints,
}

fn deserialize_input<'de, D: serde::Deserializer<'de>>(d: D) -> Result<PropertySchema, D::Error> {
    let input = PropertySchema::deserialize(d)?;
    if input.single_scalar().is_none() {
        return Err(serde::de::Error::custom("Scene arguments must be scalar"));
    }
    Ok(input)
}

impl SceneArgument {
    pub(super) fn from_schema(schema: PropertySchema) -> Option<Self> {
        let (input, limits) = schema.into_argument_parts()?;
        let argument = Self { input, limits };
        argument.validate().ok()?;
        Some(argument)
    }

    pub fn input_schema(&self) -> &PropertySchema {
        &self.input
    }

    pub fn scalar(&self) -> &ScalarSchema {
        self.input.single_scalar().expect("scalar scene argument")
    }

    pub fn limits(&self) -> &PropertyConstraints {
        &self.limits
    }

    pub fn apply_limits(&self, value: &ScalarValue) -> Option<ScalarValue> {
        if !self.scalar().ty().allows(value) {
            return None;
        }
        self.limits.constrain(value)
    }

    pub(super) fn validate(&self) -> Result<(), SceneValidationError> {
        let variable_id = self.input.id();
        self.input
            .validate()
            .map_err(|source| SceneValidationError::ArgumentSchema {
                variable_id: variable_id.to_owned(),
                source,
            })?;
        if !self.scalar().constraints().is_default() {
            return Err(SceneValidationError::ArgumentConstraints {
                variable_id: variable_id.to_owned(),
            });
        }
        self.limits.validate(&self.scalar().ty()).map_err(|source| {
            SceneValidationError::ArgumentLimits {
                variable_id: variable_id.to_owned(),
                source,
            }
        })
    }

    pub(super) fn rename(&mut self, label: String) {
        self.input.rename(label);
    }

    pub(crate) fn map_default_file(&mut self, map: impl FnOnce(&Path) -> PathBuf) {
        self.input
            .map_default_file(map)
            .expect("scalar scene argument");
    }

    pub(crate) fn set_default(
        &mut self,
        value: ScalarValue,
    ) -> Result<bool, SceneVariableEditError> {
        self.input
            .set_scalar_default(value)
            .map_err(|_| SceneVariableEditError::IncompatibleContract)
    }

    pub(crate) fn set_numeric_settings(&mut self, settings: SceneArgumentNumericSettings) -> bool {
        let Ok(changed) = self.set_default(settings.default) else {
            return false;
        };
        if !changed && self.limits == settings.constraints {
            return false;
        }
        self.limits = settings.constraints;
        true
    }
}

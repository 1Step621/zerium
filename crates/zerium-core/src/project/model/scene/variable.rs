//! A scene output is supplied either by an instance argument or a calculation.
use serde::{Deserialize, Serialize};

use crate::{
    project::{
        SceneArgument, SceneVariableEditError,
        model::scene::{SceneCalculation, SceneDefinition},
    },
    property::{PropertySchema, ScalarPropertyType, ScalarSchema},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SceneVariablePreset {
    Number,
    SignedInteger,
    UnsignedInteger,
    Boolean,
    Color,
    Text,
    File,
}

impl SceneVariablePreset {
    pub fn ty(self) -> ScalarPropertyType {
        match self {
            Self::Number => ScalarPropertyType::F32,
            Self::SignedInteger => ScalarPropertyType::I32,
            Self::UnsignedInteger => ScalarPropertyType::U32,
            Self::Boolean => ScalarPropertyType::Bool,
            Self::Color => ScalarPropertyType::Color,
            Self::Text => ScalarPropertyType::String,
            Self::File => ScalarPropertyType::File,
        }
    }

    pub(crate) fn argument(self, id: String, label: String) -> SceneVariable {
        let schema =
            PropertySchema::new_scalar(id, label.into(), ScalarSchema::for_argument(self.ty()));
        SceneVariable::argument(schema).expect("supported argument contract")
    }
}

/// Only arguments have defaults, constraints, and instance editing metadata.
/// Calculations declare a result type and never manufacture a fallback value.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum SceneVariableSource {
    Argument(SceneArgument),
    Calculation {
        id: String,
        label: String,
        output_type: ScalarPropertyType,
        program: SceneCalculation,
    },
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SceneVariable {
    source: SceneVariableSource,
}

impl SceneVariable {
    pub fn argument(schema: PropertySchema) -> Option<Self> {
        Some(Self {
            source: SceneVariableSource::Argument(SceneArgument::from_schema(schema)?),
        })
    }

    pub fn calculated(
        id: String,
        label: String,
        output_type: ScalarPropertyType,
        program: SceneCalculation,
    ) -> Self {
        Self {
            source: SceneVariableSource::Calculation {
                id,
                label,
                output_type,
                program,
            },
        }
    }

    pub fn id(&self) -> &str {
        match &self.source {
            SceneVariableSource::Argument(argument) => argument.input_schema().id(),
            SceneVariableSource::Calculation { id, .. } => id,
        }
    }

    pub fn label(&self) -> &str {
        let label = match &self.source {
            SceneVariableSource::Argument(argument) => argument.input_schema().label(),
            SceneVariableSource::Calculation { label, .. } => label,
        };
        if label.is_empty() { self.id() } else { label }
    }

    pub fn ty(&self) -> ScalarPropertyType {
        match &self.source {
            SceneVariableSource::Argument(argument) => argument.scalar().ty(),
            SceneVariableSource::Calculation { output_type, .. } => output_type.clone(),
        }
    }

    pub fn as_argument(&self) -> Option<&SceneArgument> {
        match &self.source {
            SceneVariableSource::Argument(argument) => Some(argument),
            _ => None,
        }
    }

    pub(crate) fn as_argument_mut(&mut self) -> Option<&mut SceneArgument> {
        match &mut self.source {
            SceneVariableSource::Argument(argument) => Some(argument),
            _ => None,
        }
    }

    pub fn calculation(&self) -> Option<&SceneCalculation> {
        match &self.source {
            SceneVariableSource::Calculation { program, .. } => Some(program),
            _ => None,
        }
    }

    pub(crate) fn calculation_mut(&mut self) -> Option<&mut SceneCalculation> {
        match &mut self.source {
            SceneVariableSource::Calculation { program, .. } => Some(program),
            _ => None,
        }
    }

    fn rename(&mut self, label: String) {
        match &mut self.source {
            SceneVariableSource::Argument(argument) => argument.rename(label),
            SceneVariableSource::Calculation { label: current, .. } => *current = label,
        }
    }
}

impl SceneDefinition {
    pub(crate) fn add_variable(&mut self, variable: SceneVariable) {
        self.variables_mut().push(variable);
    }

    pub(crate) fn remove_variable(
        &mut self,
        variable_id: &str,
    ) -> Result<SceneVariable, SceneVariableEditError> {
        let index = self
            .variables()
            .iter()
            .position(|variable| variable.id() == variable_id)
            .ok_or(SceneVariableEditError::VariableNotFound)?;
        if self.variables().iter().any(|variable| {
            variable.calculation().is_some_and(|calculation| {
                calculation
                    .inputs
                    .iter()
                    .any(|input| input.variable_id == variable_id)
            })
        }) {
            return Err(SceneVariableEditError::VariableInUse);
        }
        Ok(self.variables_mut().remove(index))
    }

    pub(crate) fn rename_variable(&mut self, id: &str, label: &str) -> bool {
        let label = label.trim();
        if label.is_empty()
            || self
                .variables()
                .iter()
                .any(|variable| variable.id() != id && variable.label() == label)
        {
            return false;
        }
        let Some(variable) = self.variable(id) else {
            return false;
        };
        if variable.label() == label {
            return false;
        }
        self.variable_mut(id)
            .expect("located variable")
            .rename(label.to_owned());
        true
    }

    pub(crate) fn move_variable(&mut self, variable_id: &str, offset: isize) -> bool {
        let Some(index) = self
            .variables()
            .iter()
            .position(|variable| variable.id() == variable_id)
        else {
            return false;
        };
        let Some(target) = index
            .checked_add_signed(offset)
            .filter(|target| *target < self.variables().len() && *target != index)
        else {
            return false;
        };
        self.variables_mut().swap(index, target);
        true
    }
}

//! Invalid scene definitions and rejected variable edits.
use thiserror::Error;

use crate::{
    project::{ScalarAddress, SceneId},
    property::{PropertyError, SchemaError},
};

#[derive(Clone, Copy, Debug, Error, PartialEq, Eq)]
pub enum SceneVariableEditError {
    #[error("This variable is used by a calculation. Disconnect its inputs first.")]
    VariableInUse,
    #[error("Scene variable was not found")]
    VariableNotFound,
    #[error("Binding target was not found")]
    TargetNotFound,
    #[error("Binding target is already connected")]
    TargetAlreadyBound,
    #[error("Binding target is animated")]
    TargetAnimated,
    #[error("Binding target does not support scene variables")]
    TargetNotBindable,
    #[error("Value or binding does not match the variable type")]
    IncompatibleContract,
}

/// Invalid scene references, variable definitions, or scalar connections.
#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum SceneValidationError {
    #[error("Scene variables must have an ID and name (variable '{variable_id}')")]
    InvalidVariableIdentity { variable_id: String },
    #[error("Duplicate scene variable ID '{variable_id}'")]
    DuplicateVariableId { variable_id: String },
    #[error("Unsupported calculation output type for '{variable_id}'")]
    UnsupportedCalculationType { variable_id: String },
    #[error("Invalid or duplicate input name '{name}' in '{variable_id}'")]
    InvalidInputName { variable_id: String, name: String },
    #[error("Input '{name}' in '{variable_id}' references missing variable '{target}'")]
    MissingInputVariable {
        variable_id: String,
        name: String,
        target: String,
    },
    #[error("Calculation inputs contain a cycle")]
    CalculationCycle,
    #[error("Calculation '{variable_id}' was not found")]
    CalculationNotFound { variable_id: String },
    #[error("Scene argument '{variable_id}': {source}")]
    ArgumentSchema {
        variable_id: String,
        #[source]
        source: PropertyError,
    },
    #[error("Scene argument '{variable_id}' input schema cannot constrain authored values")]
    ArgumentConstraints { variable_id: String },
    #[error("Scene argument '{variable_id}' limits: {source}")]
    ArgumentLimits {
        variable_id: String,
        #[source]
        source: SchemaError,
    },
    #[error("Variable '{variable_id}' binding {address:?}: {source}")]
    InvalidBinding {
        variable_id: String,
        address: ScalarAddress,
        #[source]
        source: SceneVariableEditError,
    },
    #[error("Scene name '{name}' is duplicated")]
    DuplicateSceneName { name: String },
    #[error("Scene '{name}': {source}")]
    InScene {
        name: String,
        #[source]
        source: Box<SceneValidationError>,
    },
    #[error("Root scene cannot be placed as an instance")]
    RootSceneInstance,
    #[error("Referenced scene {} was not found", .scene_id.get())]
    MissingScene { scene_id: SceneId },
    #[error("Scene references contain a cycle")]
    SceneCycle,
}

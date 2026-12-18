//! Evaluation failures and the scene/audio locations that produced them.
use std::sync::Arc;

use thiserror::Error;

use crate::{
    plugin::ScriptError,
    project::{AudioClipId, ScalarAddress, SceneId, SceneValidationError},
    time::Frame,
};

#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum CalculationFailure {
    #[error("{0}")]
    InvalidGraph(#[source] SceneValidationError),
    #[error("Missing variable '{0}'")]
    MissingVariable(String),
    #[error("Missing instance argument '{0}'")]
    MissingArgument(String),
    #[error("Invalid argument '{0}'")]
    InvalidArgument(String),
    #[error("{0}")]
    Script(#[source] ScriptError),
    #[error("Input '{name}': {cause}")]
    Input {
        name: String,
        variable_id: String,
        #[source]
        cause: Arc<CalculationFailure>,
    },
    #[error(transparent)]
    Argument(#[from] Arc<CalculationDiagnostic>),
}

#[derive(Clone, Debug, Error, PartialEq, Eq)]
#[error("Scene '{scene_name}' variable '{variable_label}' (item {item}): {cause}", item = address.item_id().get())]
pub struct CalculationDiagnostic {
    pub scene_id: SceneId,
    pub scene_name: String,
    pub variable_id: String,
    pub variable_label: String,
    pub address: ScalarAddress,
    #[source]
    pub cause: CalculationFailure,
}

#[derive(Clone, Debug, Error, PartialEq, Eq)]
#[error("At audio frame {frame}: {diagnostic}", frame = frame.get())]
pub struct AudioCalculationDiagnostic {
    pub frame: Frame,
    pub clip: AudioClipId,
    #[source]
    pub diagnostic: CalculationDiagnostic,
}

//! The complete editable state of one scalar.
use serde::{Deserialize, Serialize};

use crate::{
    project::{SceneVariableEditError, animation::ScalarTrack},
    property::{ScalarSchema, ScalarValue},
    time::Frame,
};

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Scalar {
    Constant(ScalarValue),
    Animated(ScalarTrack),
    Bound {
        variable_id: String,
        fallback: ScalarValue,
    },
}

impl Scalar {
    pub(in crate::project) fn is_valid_for(
        &self,
        contract: &ScalarSchema,
        duration: Frame,
    ) -> bool {
        match self {
            Self::Constant(value)
            | Self::Bound {
                fallback: value, ..
            } => contract.accepts(value),
            Self::Animated(track) => {
                contract.animatable() && track.is_valid_for(contract, duration)
            }
        }
    }

    /// A snapshot without a playback time or scene evaluation.
    pub(crate) fn initial_value(&self) -> &ScalarValue {
        match self {
            Self::Constant(value)
            | Self::Bound {
                fallback: value, ..
            } => value,
            Self::Animated(track) => track.stops()[0].value(),
        }
    }

    pub(crate) fn track(&self) -> Option<&ScalarTrack> {
        match self {
            Self::Animated(track) => Some(track),
            _ => None,
        }
    }

    pub(crate) fn track_mut(&mut self) -> Option<&mut ScalarTrack> {
        match self {
            Self::Animated(track) => Some(track),
            _ => None,
        }
    }

    pub(crate) fn variable_id(&self) -> Option<&str> {
        match self {
            Self::Bound { variable_id, .. } => Some(variable_id),
            _ => None,
        }
    }

    pub(in crate::project::model) fn bind(
        &mut self,
        id: &str,
    ) -> Result<(), SceneVariableEditError> {
        let fallback = match self {
            Self::Constant(value) => value.clone(),
            Self::Animated(_) => return Err(SceneVariableEditError::TargetAnimated),
            Self::Bound { .. } => return Err(SceneVariableEditError::TargetAlreadyBound),
        };
        *self = Self::Bound {
            variable_id: id.to_owned(),
            fallback,
        };
        Ok(())
    }

    pub(super) fn detach_binding(&mut self) {
        if let Self::Bound { fallback, .. } = self {
            *self = Self::Constant(fallback.clone());
        }
    }
}

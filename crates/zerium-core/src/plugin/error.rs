//! Plugin declarations, script execution, and output-bounds failures.
use thiserror::Error;

use crate::{media::MediaPlaybackError, property::ScalarPropertyType};

/// Failure to decode, validate, or resolve a plugin bundle.
#[derive(Debug, Error)]
pub enum PluginError {
    #[error("{owner}: {source}")]
    Playback {
        owner: String,
        #[source]
        source: MediaPlaybackError,
    },
    #[error("{owner} bounds program is invalid: {source}")]
    Bounds {
        owner: String,
        #[source]
        source: BoundsError,
    },
    #[error("invalid plugin declaration '{path}': {source}")]
    InvalidDeclaration {
        path: String,
        #[source]
        source: serde_json::Error,
    },
    #[error("{0}")]
    InvalidDefinition(String),
    #[error("{0}")]
    MissingAsset(String),
}

/// A script compilation, execution, or typed-result failure.
#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum ScriptError {
    #[error("Script compilation failed: {0}")]
    Compilation(String),
    #[error("Script execution failed: {0}")]
    Execution(String),
    #[error("Expected a number")]
    ExpectedNumber,
    #[error("Result must be finite")]
    NonFinite,
    #[error("Result does not match output type {expected:?}")]
    OutputType { expected: ScalarPropertyType },
    #[error("Result is outside the finite f32 range")]
    F32Range,
    #[error("Text result exceeds {max} bytes")]
    TextTooLong { max: usize },
    #[error("Color result must contain four components (got {len})")]
    ColorLength { len: usize },
    #[error("Color components must be finite")]
    NonFiniteColor,
}

/// A bounds program returned an invalid rectangle or projection.
#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum BoundsError {
    #[error(transparent)]
    Script(#[from] ScriptError),
    #[error("Bounds must return a map with min and max arrays")]
    ExpectedMap,
    #[error("Bounds must contain {field}")]
    MissingField { field: &'static str },
    #[error("Expected an array")]
    ExpectedArray,
    #[error("Expected {expected} components (got {actual})")]
    ComponentCount { expected: usize, actual: usize },
    #[error("Bounds minimum must not exceed maximum")]
    InvertedBounds,
    #[error("projected rectangle: minimum must not exceed maximum")]
    ProjectionOrder,
    #[error("projected rectangle: focal length and near depth must be finite and positive")]
    InvalidDepth,
    #[error("projected rectangle: rotated vertices must be finite")]
    NonFiniteVertices,
    #[error("projected rectangle: projected bounds must be finite")]
    NonFiniteProjection,
    #[error("projected rectangle: clipped edge depth must be finite")]
    NonFiniteEdge,
}

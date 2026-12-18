//! Errors from decoding and reconstructing persisted domain state.
use thiserror::Error;

use crate::{
    media::MediaPlaybackError,
    project::{ExportSettingsError, ProjectSettingsError, SceneValidationError, TimelineEditError},
    property::PropertyError,
};

#[derive(Debug, Error)]
pub enum ProjectError {
    #[error(transparent)]
    Settings(#[from] ProjectSettingsError),
    #[error(transparent)]
    ExportSettings(#[from] ExportSettingsError),
    #[error(transparent)]
    Playback(#[from] MediaPlaybackError),
    #[error("{context}: {source}")]
    Edit {
        context: &'static str,
        #[source]
        source: TimelineEditError,
    },
    #[error("{owner}: {source}")]
    Property {
        owner: String,
        #[source]
        source: PropertyError,
    },
    #[error(transparent)]
    Scene(#[from] SceneValidationError),
    #[error("{message}")]
    Encode {
        message: String,
        #[source]
        source: serde_json::Error,
    },
    #[error("{message}")]
    InvalidFormat {
        message: String,
        #[source]
        source: serde_json::Error,
    },
    #[error("{0}")]
    InvalidData(String),
    #[error("{0}")]
    UnsupportedFormat(String),
    #[error("{message}")]
    Io {
        message: String,
        #[source]
        source: std::io::Error,
    },
}

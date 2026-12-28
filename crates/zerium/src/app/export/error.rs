//! Failures of the application export workflow, preserving engine causes.
use std::path::PathBuf;

use thiserror::Error;
use zerium_core::project::ExportSettingsError;

use crate::engine::{
    input::MediaError,
    output::EncodingError,
    processing::{audio::AudioTimelineError, visual::RenderError},
};

#[derive(Debug, Error)]
pub(crate) enum ExportError {
    #[error("Export cancelled")]
    Cancelled,
    #[error("Export input closed before rendering completed")]
    InputClosed,
    #[error("There is not enough GPU memory to export this project")]
    GpuOutOfMemory,
    #[error(transparent)]
    InvalidSettings(#[from] ExportSettingsError),
    #[error("There are no items to export on the timeline")]
    EmptyTimeline,
    #[error("The export range is empty or outside the timeline")]
    InvalidRange,
    #[error(transparent)]
    Media(MediaError),
    #[error(transparent)]
    Render(#[from] RenderError),
    #[error(transparent)]
    Audio(#[from] AudioTimelineError),
    #[error(transparent)]
    Encoding(EncodingError),
    #[error("GPU export operation failed: {0}")]
    Gpu(#[source] wgpu::Error),
    #[error("Failed to {action} '{}': {source}", path.display())]
    Io {
        action: &'static str,
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("Failed to start {worker} thread: {source}")]
    WorkerStart {
        worker: &'static str,
        #[source]
        source: std::io::Error,
    },
    #[error("{worker} thread terminated unexpectedly")]
    WorkerStopped { worker: &'static str },
}

impl From<EncodingError> for ExportError {
    fn from(error: EncodingError) -> Self {
        match error {
            EncodingError::Cancelled => Self::Cancelled,
            error => Self::Encoding(error),
        }
    }
}

impl From<MediaError> for ExportError {
    fn from(error: MediaError) -> Self {
        match error {
            MediaError::Cancelled => Self::Cancelled,
            error => Self::Media(error),
        }
    }
}

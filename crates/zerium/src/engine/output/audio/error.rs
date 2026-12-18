//! Audio output device and timeline playback failures.
use crate::engine::processing::audio::AudioTimelineError;
use thiserror::Error;

#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub(crate) enum AudioPlaybackError {
    #[error("No audio output device was found")]
    DeviceUnavailable,
    #[error("{0}")]
    Failed(String),
    #[error(transparent)]
    Timeline(#[from] AudioTimelineError),
}

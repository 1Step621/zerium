//! Audio mixing input and calculation failures.
use crate::engine::input::MediaError;
use thiserror::Error;
use zerium_core::{
    project::{AudioCalculationDiagnostic, AudioClipId},
    time::Frame,
};

#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub(crate) enum AudioTimelineError {
    #[error(
        "Failed to process audio input '{}' (item {:?}): {error}",
        clip.input_id,
        clip.item_id
    )]
    Media {
        clip: AudioClipId,
        #[source]
        error: MediaError,
    },
    #[error("Audio render range is too large")]
    RangeTooLarge,
    /// The diagnostic is boxed to keep the error small on the mixing path.
    #[error("{0}")]
    Calculation(Box<AudioCalculationDiagnostic>),
    #[error("Missing gain for audio clip {clip:?} at sample {sample}")]
    MissingGain { clip: AudioClipId, sample: Frame },
}

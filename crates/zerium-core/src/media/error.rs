//! Invalid media metadata and source playback contracts.
use thiserror::Error;

/// Invalid source timing or playback properties.
#[derive(Clone, Debug, thiserror::Error, PartialEq, Eq)]
pub enum MediaPlaybackError {
    #[error(
        "Playback speed must be between {}× and {}×",
        super::TimeMapping::MIN_SPEED,
        super::TimeMapping::MAX_SPEED
    )]
    InvalidSpeed,
    #[error("Source interval must have a finite nonnegative start and a finite positive duration")]
    InvalidSourceRange,
    #[error("Invalid media end behavior")]
    InvalidEndBehavior,
}

#[derive(Clone, Copy, Debug, Error, PartialEq, Eq)]
pub enum MediaMetadataError {
    #[error("media duration must be nonnegative, and positive for temporal media")]
    InvalidDuration,
    #[error("visual media dimensions must be non-zero")]
    InvalidDimensions,
    #[error("video frame count must be non-zero")]
    EmptyVideo,
    #[error("image sequences require unique file names without directory components")]
    InvalidImageSequence,
    #[error("audio channel count and sample rate must be non-zero")]
    InvalidAudio,
}

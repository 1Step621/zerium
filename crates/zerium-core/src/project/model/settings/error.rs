//! Invalid project timing and export settings.
use thiserror::Error;

use crate::{
    project::{ItemId, TimelineEditError},
    time::FrameRateParseError,
};

#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum ProjectSettingsError {
    #[error(transparent)]
    Export(#[from] ExportSettingsError),
    #[error("Items would overlap at the new frame rate")]
    ItemsOverlap,
    #[error("Item {} would be shorter than one frame at the new frame rate", .item_id.get())]
    ItemBelowFrame { item_id: ItemId },
    #[error("Item {item_id:?} at the new frame rate: {source}")]
    InvalidItem {
        item_id: ItemId,
        #[source]
        source: Box<TimelineEditError>,
    },
    #[error(transparent)]
    InvalidFrameRate(#[from] FrameRateParseError),
    #[error("Frame position is too large")]
    FramePositionOverflow,
}

#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum ExportSettingsError {
    #[error("Export destination must not be empty")]
    EmptyDestination,
    #[error("The selected codecs are not supported by the export container")]
    UnsupportedCodecs,
    #[error("HDR output requires 10-bit encoding")]
    HdrBitDepth,
    #[error("Video bitrate must be {min}–{max} kbps")]
    VideoBitrate { min: u32, max: u32 },
    #[error("YUV420 output requires even dimensions")]
    UnevenDimensions,
    #[error("10-bit AV1 requires dimensions of at least 64 × 64")]
    Av1DimensionLimit,
    #[error("Invalid export audio settings")]
    AudioSettings,
}

//! Media discovery, decoding and visual input generation.
mod error;
pub(crate) use error::MediaError;
use std::path::Path;

use zerium_core::media::{MediaMetadata, MediaRevision, MediaTarget};

use crate::engine::{GstreamerPipeline, initialize_gstreamer};

mod audio;
mod decode;
mod discovery;
mod metadata;
mod stream_selection;
mod visual;

pub(crate) use self::{
    audio::{AudioDecodeSession, AudioFormat},
    metadata::{MediaReadings, prepare_import},
    visual::{
        DecodedFrame, FallbackPolicy, FrameCache, FrameData, FrameProducer, FrameRequest,
        FrameSource, PixelPlane, RasterSize, VideoColor, VideoColorConversion, VideoFrame,
        VideoGeometry, VideoPixels, VisualFrame, WorkerAffinity, YuvConversion, YuvFormat,
        yuv_format,
    },
};
use self::{
    decode::{DecodePipeline, configure_decode_source, configure_video_decoders, file_uri},
    discovery::probe_streams,
    metadata::read_file_revision,
};

/// Reader IDs are part of the plugin contract. State belongs to decoder sessions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MediaReader {
    Audio,
    Video,
    Raster,
    Svg,
    ImageSequence,
}

impl MediaReader {
    fn resolve(id: &str) -> Result<Self, MediaError> {
        match id {
            "zerium.audio" => Ok(Self::Audio),
            "zerium.video" => Ok(Self::Video),
            "zerium.image" => Ok(Self::Raster),
            "zerium.svg" => Ok(Self::Svg),
            "zerium.image_sequence" => Ok(Self::ImageSequence),
            _ => Err(MediaError::ReaderUnavailable(format!(
                "Media reader '{id}' is not registered"
            ))),
        }
    }

    fn revision(self, path: &Path) -> std::io::Result<MediaRevision> {
        match self {
            Self::ImageSequence => visual::image::directory_revision(path),
            _ => read_file_revision(path),
        }
    }

    fn probe(self, path: &Path, target: MediaTarget) -> Result<Option<MediaMetadata>, MediaError> {
        match (self, target) {
            (Self::Audio, MediaTarget::Audio) | (Self::Video, MediaTarget::Visual) => {
                probe_streams(path, target)
            }
            (Self::Raster, MediaTarget::Visual) => visual::image::probe_raster(path).map(Some),
            (Self::Svg, MediaTarget::Visual) => visual::image::probe_svg(path).map(Some),
            (Self::ImageSequence, MediaTarget::Visual) => {
                visual::image::probe_sequence(path).map(Some)
            }
            _ => Ok(None),
        }
    }
}

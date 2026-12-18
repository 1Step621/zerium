//! Audio and visual output, with common stream encoding contracts.
mod error;
pub(crate) use error::EncodingError;
pub(crate) mod audio;
pub(crate) mod visual;
use zerium_core::{
    project::{
        AudioCodec, ExportBitDepth, ExportColorSettings, ExportContainer, ExportSettings,
        ProjectResolution, VideoCodec,
    },
    time::FrameRate,
};

use crate::engine::input::AudioFormat;

#[derive(Clone, Copy, Debug)]
pub(crate) struct VideoDimensions {
    pub(crate) width: u32,
    pub(crate) height: u32,
}

impl VideoDimensions {
    pub(crate) fn validate(self) -> Result<Self, EncodingError> {
        if self.width == 0 || self.height == 0 {
            return Err(EncodingError::EmptyDimensions);
        }
        // Raw-video caps and aligned plane strides use signed 32-bit dimensions.
        if self.width > i32::MAX as u32 / 4 || self.height > i32::MAX as u32 {
            return Err(EncodingError::DimensionsOverflow);
        }
        Ok(self)
    }
}

#[derive(Clone, Copy)]
pub(crate) struct EncodingSettings {
    pub(crate) color: ExportColorSettings,
    pub(crate) container: ExportContainer,
    pub(crate) gif_loop: bool,
    pub(crate) video_codec: VideoCodec,
    pub(crate) audio_codec: AudioCodec,
    pub(crate) video_bitrate_kbps: Option<u32>,
    pub(crate) audio_bitrate_kbps: u32,
    pub(crate) output: VideoDimensions,
    pub(crate) frame_rate: FrameRate,
    pub(crate) gop: u32,
    pub(crate) audio: Option<AudioFormat>,
}

impl EncodingSettings {
    /// Translate project settings into the encoder's stream and frame contracts.
    pub(crate) fn from_project(
        settings: &ExportSettings,
        resolution: ProjectResolution,
        frame_rate: FrameRate,
        audio: Option<AudioFormat>,
    ) -> Result<Self, EncodingError> {
        let output = VideoDimensions {
            width: resolution.width(),
            height: resolution.height(),
        }
        .validate()?;
        Ok(Self {
            color: settings.color,
            container: settings.container,
            gif_loop: settings.gif_loop,
            video_codec: settings.video_codec,
            audio_codec: settings.audio_codec,
            video_bitrate_kbps: settings.video_bitrate_kbps,
            audio_bitrate_kbps: settings.audio_bitrate_kbps,
            output,
            frame_rate,
            gop: frame_rate.fps().round().clamp(1., f64::from(u32::MAX)) as u32,
            audio,
        })
    }

    pub(crate) fn pixel_format(self) -> VideoPixelFormat {
        if self.container == ExportContainer::Gif {
            VideoPixelFormat::Rgba
        } else {
            self.color.depth.into()
        }
    }
}

/// Raw pixel layout exchanged between rendering and encoding.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum VideoPixelFormat {
    Nv12,
    P010,
    Rgba,
}

impl From<ExportBitDepth> for VideoPixelFormat {
    fn from(depth: ExportBitDepth) -> Self {
        match depth {
            ExportBitDepth::Eight => Self::Nv12,
            ExportBitDepth::Ten => Self::P010,
        }
    }
}

impl VideoPixelFormat {
    /// Unpadded byte length of a plane row for the given frame width.
    pub(crate) fn row_bytes(self, width: u32) -> u32 {
        match self {
            Self::Nv12 => width,
            Self::P010 => width * 2,
            Self::Rgba => width * 4,
        }
    }
}

/// Pixel or bitstream input accepted by the media output adapter.
#[derive(Clone, Copy)]
pub(crate) enum VideoEncoderInput {
    Raw(VideoPixelFormat),
    Encoded,
}

pub(crate) struct VideoEncoderFrame {
    pub(crate) index: u64,
    pub(crate) data: Vec<u8>,
    pub(crate) keyframe: bool,
}

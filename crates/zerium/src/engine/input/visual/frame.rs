//! Pixel dimensions, presentation intervals and shared image data.
use std::sync::Arc;

use zerium_core::{project::ProjectResolution, time::Time};

use super::VideoFrame;
use crate::engine::input::MediaError;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct RasterSize {
    pub(crate) width: u32,
    pub(crate) height: u32,
}

impl RasterSize {
    /// Bound each allocation independently of the cache retention budget.
    pub(super) fn check_allocation(self) -> Result<(), MediaError> {
        const MAX_PIXELS: u64 =
            ProjectResolution::MAX_DIMENSION as u64 * ProjectResolution::MAX_DIMENSION as u64;
        if self.width == 0
            || self.height == 0
            || u64::from(self.width) * u64::from(self.height) > MAX_PIXELS
        {
            return Err(MediaError::ResourceLimit(format!(
                "invalid raster dimensions {}x{}",
                self.width, self.height
            )));
        }
        Ok(())
    }

    pub(super) fn fit(self, (source_width, source_height): (u32, u32)) -> Option<(u32, u32)> {
        if source_width == 0 || source_height == 0 || self.width == 0 || self.height == 0 {
            return None;
        }
        let scale = (f64::from(self.width) / f64::from(source_width))
            .min(f64::from(self.height) / f64::from(source_height))
            .min(1.);
        Some((
            (f64::from(source_width) * scale).round().max(1.) as u32,
            (f64::from(source_height) * scale).round().max(1.) as u32,
        ))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DecodedFrame {
    pub(crate) presentation_time: Time,
    pub(super) end_time: Time,
    /// Preserve the decoded image's identity through selection, preview and export.
    pub(crate) frame: Arc<VisualFrame>,
}

impl DecodedFrame {
    pub(super) fn still(frame: Arc<VisualFrame>) -> Self {
        Self {
            presentation_time: Time::ZERO,
            end_time: Time::ZERO,
            frame,
        }
    }

    // PTS is rounded to nanoseconds. Use this same boundary for the start
    // of a picture and the exclusive end of its predecessor.
    pub(super) fn coverage_start(&self) -> Time {
        self.presentation_time - Time::new(1e-9).expect("finite timestamp tolerance")
    }

    pub(crate) fn covers(&self, time: Time) -> bool {
        if self.end_time == self.presentation_time {
            return time == self.presentation_time;
        }
        self.coverage_start() <= time && time < self.end_time
    }
}

/// CPU pixels or GPU-decoded textures. Video stays in YUV or on the GPU
/// until upload; images and text use display-encoded, straight-alpha RGBA8.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct VisualFrame {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) data: FrameData,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum FrameData {
    Rgba(Arc<[u8]>),
    Video(Arc<VideoFrame>),
}

impl VisualFrame {
    pub(super) fn video(frame: VideoFrame) -> Self {
        let [width, height] = frame.geometry.display_size();
        Self {
            width,
            height,
            data: FrameData::Video(Arc::new(frame)),
        }
    }

    pub(crate) fn rgba(width: u32, height: u32, rgba: impl Into<Arc<[u8]>>) -> Self {
        Self {
            width,
            height,
            data: FrameData::Rgba(rgba.into()),
        }
    }

    /// Check the pixel layout independently of a consumer's GPU limits.
    pub(crate) fn validate(&self) -> Result<(), MediaError> {
        if self.width == 0 || self.height == 0 {
            return Err(MediaError::InvalidInput(
                "frame dimensions must be non-zero".into(),
            ));
        }
        if let FrameData::Video(video) = &self.data {
            if video.geometry.display_size() != [self.width, self.height] {
                return Err(MediaError::InvalidInput(
                    "Invalid decoded video dimensions".into(),
                ));
            }
            return Ok(());
        }
        let expected_len = usize::try_from(self.width)
            .ok()
            .and_then(|width| {
                usize::try_from(self.height)
                    .ok()
                    .and_then(|height| width.checked_mul(height))
            })
            .and_then(|pixels| pixels.checked_mul(4))
            .ok_or_else(|| MediaError::InvalidInput("frame size overflow".into()))?;
        if self.byte_len() != expected_len {
            return Err(MediaError::InvalidInput(format!(
                "frame has {} bytes but {} were expected",
                self.byte_len(),
                expected_len
            )));
        }
        Ok(())
    }

    pub(crate) fn byte_len(&self) -> usize {
        match &self.data {
            FrameData::Rgba(bytes) => bytes.len(),
            FrameData::Video(frame) => frame.byte_len(),
        }
    }
}

//! Square-pixel layout and inverse display transform shared by both decoders.
use gstreamer_pbutils::{DiscovererVideoInfo, prelude::DiscovererStreamInfoExt};
use gstreamer_video::VideoOrientationMethod as Orientation;

use super::MediaError;

/// GStreamer normalizes scan mode and pixel aspect ratio before upload.
/// The orientation remains metadata until the final plane conversion.
#[derive(Clone, Copy, Debug)]
pub(in crate::engine::input) struct VideoLayout {
    pub geometry: VideoGeometry,
    pub interlaced: bool,
    pub needs_scaling: bool,
}

impl VideoLayout {
    pub(in crate::engine::input) fn new(video: &DiscovererVideoInfo) -> Result<Self, MediaError> {
        let (width, height) = (video.width(), video.height());
        let par = video.par();
        let square_width = if par.numer() > 0 && par.denom() > 0 {
            let den = par.denom() as u64;
            (u64::from(width) * par.numer() as u64 + den / 2) / den
        } else {
            u64::from(width)
        };
        if width == 0
            || height == 0
            || square_width == 0
            || square_width > i32::MAX as u64
            || height > i32::MAX as u32
        {
            return Err(MediaError::InvalidInput("Invalid video dimensions".into()));
        }
        let orientation = video
            .tags()
            .as_deref()
            .and_then(Orientation::from_tag)
            .unwrap_or(Orientation::Identity);
        Ok(Self {
            geometry: VideoGeometry::new(square_width as u32, height, orientation),
            interlaced: video.is_interlaced(),
            needs_scaling: square_width != u64::from(width),
        })
    }
}

/// Coordinates are relative to the actual decoded planes. Apply only a
/// remaining explicit crop, since decoders may already remove padding.
#[derive(Clone, Copy, Debug)]
pub(crate) struct VideoGeometry {
    pub(crate) plane_size: [u32; 2],
    visible: [u32; 4],
    pub(super) orientation: Orientation,
}

impl VideoGeometry {
    pub(super) fn new(width: u32, height: u32, orientation: Orientation) -> Self {
        Self {
            plane_size: [width, height],
            visible: [0, 0, width, height],
            orientation,
        }
    }

    pub(super) fn with_crop(mut self, buffer: &gstreamer::BufferRef) -> Result<Self, MediaError> {
        if let Some(meta) = buffer.meta::<gstreamer_video::VideoCropMeta>() {
            let (x, y, w, h) = meta.rect();
            let [width, height] = self.plane_size;
            if w == 0 || h == 0 || w > width || h > height || x > width - w || y > height - h {
                return Err(MediaError::InvalidInput(
                    "Invalid video crop rectangle".into(),
                ));
            }
            self.visible = [x, y, w, h];
        }
        Ok(self)
    }

    // Signed permutation mapping display coordinates back to the source.
    // Rows describe the source x and y axes respectively.
    fn axes(self) -> [[i32; 2]; 2] {
        match self.orientation {
            Orientation::_90r => [[0, 1], [-1, 0]],
            Orientation::_180 => [[-1, 0], [0, -1]],
            Orientation::_90l => [[0, -1], [1, 0]],
            Orientation::Horiz => [[-1, 0], [0, 1]],
            Orientation::Vert => [[1, 0], [0, -1]],
            Orientation::UlLr => [[0, 1], [1, 0]],
            Orientation::UrLl => [[0, -1], [-1, 0]],
            _ => [[1, 0], [0, 1]],
        }
    }

    pub(crate) fn display_size(self) -> [u32; 2] {
        let [_, _, width, height] = self.visible;
        if self.axes()[0][0] == 0 {
            [height, width]
        } else {
            [width, height]
        }
    }

    /// Two affine rows acting on pixel centers (x, y, 1). A reversed axis
    /// starts at the far edge of the crop, so no half-pixel offset is needed.
    pub(crate) fn source_transform(self) -> [[f32; 3]; 2] {
        let axes = self.axes();
        std::array::from_fn(|axis| {
            let [x, y] = axes[axis];
            let mut origin = self.visible[axis];
            if x < 0 || y < 0 {
                origin += self.visible[axis + 2];
            }
            [x as f32, y as f32, origin as f32]
        })
    }
}

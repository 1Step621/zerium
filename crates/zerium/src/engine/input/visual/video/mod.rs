//! Persistent video decoding shared by preview and export.
use std::sync::Mutex;

use gstreamer as gst;
use gstreamer_video as video;
use video::prelude::*;

use crate::engine::input::MediaError;

mod color;
mod decoder;
mod geometry;

pub(crate) use color::{ColorConversion as VideoColorConversion, VideoColor};
pub(crate) use geometry::VideoGeometry;
pub(in crate::engine::input) use geometry::VideoLayout;

pub(super) use decoder::VideoDecodeSession;

/// CPU pixels or GPU-decoded planes until first upload, then an owned RGB texture.
/// Conversion releases the decoder's output once the GPU has finished reading it.
pub(crate) struct VideoFrame {
    info: video::VideoInfo,
    pub(crate) geometry: VideoGeometry,
    storage: Mutex<FrameStorage>,
}

enum FrameStorage {
    Cpu(gst::Buffer),
    GpuPlanes {
        device: wgpu::Device,
        planes: gpu_video::VideoTexture,
        format: YuvFormat,
    },
    LinearTexture {
        device: wgpu::Device,
        texture: wgpu::Texture,
    },
}

impl std::fmt::Debug for VideoFrame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VideoFrame")
            .field("info", &self.info)
            .finish_non_exhaustive()
    }
}

impl PartialEq for VideoFrame {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
    }
}

impl Eq for VideoFrame {}

impl VideoFrame {
    pub(crate) fn is_hdr(&self) -> bool {
        use video::VideoTransferFunction as Transfer;
        matches!(
            self.info.colorimetry().transfer(),
            Transfer::AribStdB67 | Transfer::Smpte2084
        )
    }

    fn from_cpu(
        info: video::VideoInfo,
        buffer: gst::Buffer,
        orientation: video::VideoOrientationMethod,
    ) -> Result<Self, MediaError> {
        let geometry =
            VideoGeometry::new(info.width(), info.height(), orientation).with_crop(&buffer)?;
        Ok(Self {
            info,
            geometry,
            storage: Mutex::new(FrameStorage::Cpu(buffer)),
        })
    }

    fn from_gpu(
        info: video::VideoInfo,
        device: &wgpu::Device,
        planes: gpu_video::VideoTexture,
        format: YuvFormat,
        orientation: video::VideoOrientationMethod,
    ) -> Self {
        Self {
            geometry: VideoGeometry::new(info.width(), info.height(), orientation),
            info,
            storage: Mutex::new(FrameStorage::GpuPlanes {
                device: device.clone(),
                planes,
                format,
            }),
        }
    }

    pub(crate) fn gpu_planes(
        &self,
        device: &wgpu::Device,
    ) -> Result<Option<(gpu_video::VideoTexture, YuvFormat)>, MediaError> {
        match &*self.storage.lock().unwrap_or_else(|e| e.into_inner()) {
            FrameStorage::GpuPlanes {
                device: owner,
                planes,
                format,
            } if owner == device => Ok(Some((planes.clone(), *format))),
            FrameStorage::GpuPlanes { .. } => Err(MediaError::External(
                "A video frame cannot be reused on a different GPU device".into(),
            )),
            _ => Ok(None),
        }
    }

    fn buffer(&self) -> Option<gst::Buffer> {
        match &*self.storage.lock().unwrap_or_else(|e| e.into_inner()) {
            FrameStorage::Cpu(buffer) => Some(buffer.clone()),
            FrameStorage::GpuPlanes { .. } | FrameStorage::LinearTexture { .. } => None,
        }
    }

    pub(crate) fn linear_texture(
        &self,
        device: &wgpu::Device,
    ) -> Result<Option<wgpu::Texture>, MediaError> {
        match &*self.storage.lock().unwrap_or_else(|e| e.into_inner()) {
            FrameStorage::Cpu(_) | FrameStorage::GpuPlanes { .. } => Ok(None),
            FrameStorage::LinearTexture {
                device: owner,
                texture,
            } if owner == device => Ok(Some(texture.clone())),
            FrameStorage::LinearTexture { .. } => Err(MediaError::External(
                "A video frame cannot be reused on a different GPU device".into(),
            )),
        }
    }

    pub(crate) fn store_linear_texture(&self, device: &wgpu::Device, texture: &wgpu::Texture) {
        *self.storage.lock().unwrap_or_else(|e| e.into_inner()) = FrameStorage::LinearTexture {
            device: device.clone(),
            texture: texture.clone(),
        };
    }

    pub(crate) fn map_cpu_pixels(&self) -> Result<MappedVideoFrame, MediaError> {
        let buffer = self
            .buffer()
            .ok_or_else(|| MediaError::External("Video pixels are already GPU resident".into()))?;
        map_pixels(buffer, &self.info)
    }

    pub(crate) fn byte_len(&self) -> usize {
        // Budget for either the source planes (including padding) or the owned
        // linear RGBA16Float texture that replaces them after conversion.
        self.info
            .size()
            .max(self.info.width() as usize * self.info.height() as usize * 8)
    }
}

/// Owns the map so borrowed plane slices remain valid through queue.write_texture.
pub(crate) struct MappedVideoFrame(video::VideoFrame<video::video_frame::Readable>);

impl MappedVideoFrame {
    pub(crate) fn pixels(&self) -> Result<VideoPixels<'_>, MediaError> {
        let frame = &self.0;
        if let Some((subsampling, bit_depth)) = yuv_layout(frame.format()) {
            let format = yuv_format(frame.info(), subsampling, bit_depth)
                .ok_or_else(|| MediaError::External("Unsupported YUV color metadata".into()))?;
            let plane = |index| {
                let [width, height] = format.plane_size(frame.width(), frame.height(), index);
                self.plane(index, width * format.bytes_per_sample(), height)
            };
            Ok(VideoPixels::Yuv {
                format,
                planes: [plane(0)?, plane(1)?, plane(2)?],
            })
        } else {
            Ok(VideoPixels::Rgba {
                plane: self.plane(0, frame.width() * 4, frame.height())?,
                color: VideoColor::from_info(frame.info()),
            })
        }
    }

    fn plane(&self, index: usize, row_bytes: u32, rows: u32) -> Result<PixelPlane<'_>, MediaError> {
        let stride = u32::try_from(self.0.plane_stride()[index])
            .map_err(|error| MediaError::External(error.to_string()))?;
        let bytes = self
            .0
            .plane_data(index as u32)
            .map_err(|error| MediaError::External(error.to_string()))?;
        let required = (rows.saturating_sub(1) as usize)
            .checked_mul(stride as usize)
            .and_then(|size| size.checked_add(row_bytes as usize))
            .ok_or_else(|| MediaError::External("Video plane size overflow".into()))?;
        if row_bytes > stride || bytes.len() < required {
            return Err(MediaError::External("Invalid video plane layout".into()));
        }
        Ok(PixelPlane { bytes, stride })
    }
}

fn yuv_layout(format: video::VideoFormat) -> Option<([u32; 2], u32)> {
    use video::VideoFormat as F;
    match format {
        F::I420 => Some(([2, 2], 8)),
        F::I42010le => Some(([2, 2], 10)),
        F::I42012le => Some(([2, 2], 12)),
        F::Y42b => Some(([2, 1], 8)),
        F::I42210le => Some(([2, 1], 10)),
        F::I42212le => Some(([2, 1], 12)),
        F::Y444 => Some(([1, 1], 8)),
        F::Y44410le => Some(([1, 1], 10)),
        F::Y44412le => Some(([1, 1], 12)),
        _ => None,
    }
}

fn map_pixels(
    buffer: gst::Buffer,
    info: &video::VideoInfo,
) -> Result<MappedVideoFrame, MediaError> {
    use video::VideoFormat as F;
    let mapped = video::VideoFrame::from_buffer_readable(buffer, info)
        .map_err(|_| MediaError::External("Could not map decoded video pixels".into()))?;
    let info = mapped.info();
    if info.format() == F::Rgba
        || yuv_layout(info.format()).is_some_and(|(subsampling, bit_depth)| {
            yuv_format(info, subsampling, bit_depth).is_some()
        })
    {
        return Ok(MappedVideoFrame(mapped));
    }
    let format = match info.format() {
        F::Nv12 => F::I420,
        F::P01010le => F::I42010le,
        _ => F::Rgba,
    };
    let mut builder = video::VideoInfo::builder(format, mapped.width(), mapped.height());
    if format == F::Rgba {
        let color = info.colorimetry();
        builder = builder.colorimetry(&video::VideoColorimetry::new(
            video::VideoColorRange::Range0_255,
            video::VideoColorMatrix::Rgb,
            color.transfer(),
            color.primaries(),
        ));
    } else {
        builder = builder
            .colorimetry(&info.colorimetry())
            .chroma_site(info.chroma_site());
    }
    let info = builder
        .build()
        .map_err(|error| MediaError::External(error.to_string()))?;
    let buffer = gst::Buffer::with_size(info.size())
        .map_err(|error| MediaError::External(error.to_string()))?;
    let mut output = video::VideoFrame::from_buffer_writable(buffer, &info)
        .map_err(|_| MediaError::External("Could not map converted video pixels".into()))?;
    video::VideoConverter::new(mapped.info(), &info, None)
        .map_err(|error| MediaError::External(error.to_string()))?
        .frame(&mapped, &mut output);
    map_pixels(output.into_buffer(), &info)
}

/// Color metadata shared by CPU and GPU decoded planes.
pub(crate) fn yuv_format(
    info: &video::VideoInfo,
    subsampling: [u32; 2],
    bit_depth: u32,
) -> Option<YuvFormat> {
    let color = info.colorimetry();
    let matrix = match color.matrix() {
        video::VideoColorMatrix::Bt709 => YuvMatrix::Bt709,
        video::VideoColorMatrix::Bt2020 => YuvMatrix::Bt2020,
        video::VideoColorMatrix::Bt601 | video::VideoColorMatrix::Unknown => YuvMatrix::Bt601,
        _ => return None,
    };
    let chroma = info.chroma_site();
    Some(YuvFormat {
        subsampling,
        bit_depth,
        matrix,
        color: VideoColor::from_info(info),
        full_range: color.range() == video::VideoColorRange::Range0_255,
        chroma_location: match (
            chroma.contains(video::VideoChromaSite::H_COSITED),
            chroma.contains(video::VideoChromaSite::V_COSITED),
        ) {
            (true, true) => ChromaLocation::TopLeft,
            (true, false) => ChromaLocation::Left,
            (false, true) => ChromaLocation::Top,
            (false, false) => ChromaLocation::Center,
        },
    })
}

/// Planar YUV layout and color metadata, independent of pixel storage.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct YuvFormat {
    pub(crate) subsampling: [u32; 2],
    pub(crate) bit_depth: u32,
    pub(crate) matrix: YuvMatrix,
    pub(crate) color: VideoColor,
    pub(crate) full_range: bool,
    pub(crate) chroma_location: ChromaLocation,
}

/// Borrowed pixels retain their producer's row padding until GPU upload.
pub(crate) struct PixelPlane<'a> {
    pub(crate) bytes: &'a [u8],
    pub(crate) stride: u32,
}

pub(crate) enum VideoPixels<'a> {
    Rgba {
        plane: PixelPlane<'a>,
        color: VideoColor,
    },
    Yuv {
        format: YuvFormat,
        planes: [PixelPlane<'a>; 3],
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum YuvMatrix {
    Bt601,
    Bt709,
    Bt2020,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ChromaLocation {
    Left,
    Center,
    TopLeft,
    Top,
}

impl ChromaLocation {
    pub(crate) fn position_256(self) -> [i64; 2] {
        match self {
            Self::Left => [0, 128],
            Self::Center => [128, 128],
            Self::TopLeft => [0, 0],
            Self::Top => [128, 0],
        }
    }
}

impl YuvFormat {
    pub(crate) fn plane_size(&self, width: u32, height: u32, plane: usize) -> [u32; 2] {
        if plane == 0 {
            [width, height]
        } else {
            [
                width.div_ceil(self.subsampling[0]),
                height.div_ceil(self.subsampling[1]),
            ]
        }
    }

    pub(crate) fn bytes_per_sample(&self) -> u32 {
        if self.bit_depth > 8 { 2 } else { 1 }
    }

    pub(crate) fn conversion(&self) -> YuvConversion {
        let (kr, kb) = match self.matrix {
            YuvMatrix::Bt601 => (0.299, 0.114),
            YuvMatrix::Bt709 => (0.2126, 0.0722),
            YuvMatrix::Bt2020 => (0.2627, 0.0593),
        };
        let kg = 1. - kr - kb;
        let shift = (1u32 << (self.bit_depth - 8)) as f32;
        let max = ((1u32 << self.bit_depth) - 1) as f32;
        let (y_offset, y_scale, c_scale) = if self.full_range {
            (0., 1. / max, 1. / max)
        } else {
            (16. * shift, 1. / (219. * shift), 1. / (224. * shift))
        };
        let origin = self
            .chroma_location
            .position_256()
            .map(|position| 0.5 + position as f32 / 256.);
        YuvConversion {
            offset: [y_offset, 128. * shift, 128. * shift, 0.],
            scale: [y_scale, c_scale, c_scale, 0.],
            red: [1., 0., 2. * (1. - kr), 0.],
            green: [1., -2. * kb * (1. - kb) / kg, -2. * kr * (1. - kr) / kg, 0.],
            blue: [1., 2. * (1. - kb), 0., 0.],
            color: self.color.conversion(),
            chroma: [
                self.subsampling[0] as f32,
                self.subsampling[1] as f32,
                if self.subsampling[0] == 1 {
                    0.5
                } else {
                    origin[0]
                },
                if self.subsampling[1] == 1 {
                    0.5
                } else {
                    origin[1]
                },
            ],
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct YuvConversion {
    pub(crate) offset: [f32; 4],
    pub(crate) scale: [f32; 4],
    pub(crate) red: [f32; 4],
    pub(crate) green: [f32; 4],
    pub(crate) blue: [f32; 4],
    pub(crate) chroma: [f32; 4],
    pub(crate) color: VideoColorConversion,
}

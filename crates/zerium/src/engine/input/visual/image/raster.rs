//! Still raster images, independent of video pipelines and seeking.
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use image::{
    DynamicImage, ImageDecoder as RasterImageDecoder, ImageReader as RasterReader,
    metadata::Orientation,
};
use zerium_core::{
    media::{MediaKind, MediaMetadata},
    time::Time,
};

use crate::engine::input::{
    FrameCache, FrameData, MediaError, RasterSize, VisualFrame, visual::image::resize::resize,
};

pub(in crate::engine::input) fn probe(path: &Path) -> Result<MediaMetadata, MediaError> {
    let (width, height) = image_dimensions(path)?;
    Ok(MediaMetadata {
        duration: Time::ZERO,
        kind: MediaKind::Image { width, height },
    })
}

fn open_decoder(path: &Path) -> Result<impl RasterImageDecoder, MediaError> {
    RasterReader::open(path)
        .and_then(RasterReader::with_guessed_format)
        .map_err(|error| MediaError::External(error.to_string()))?
        .into_decoder()
        .map_err(|error| MediaError::External(error.to_string()))
}

/// Header inspection shared by standalone images and directory sequences.
pub(super) fn image_dimensions(path: &Path) -> Result<(u32, u32), MediaError> {
    let mut decoder = open_decoder(path)?;
    let (mut width, mut height) = decoder.dimensions();
    if let Orientation::Rotate90
    | Orientation::Rotate270
    | Orientation::Rotate90FlipH
    | Orientation::Rotate270FlipH = decoder
        .orientation()
        .map_err(|error| MediaError::External(error.to_string()))?
    {
        std::mem::swap(&mut width, &mut height);
    }
    Ok((width, height))
}

/// Decode the pixels once, with the same orientation used during discovery.
pub(super) fn decode_image(
    path: &Path,
    cancelled: &AtomicBool,
) -> Result<image::RgbaImage, MediaError> {
    if cancelled.load(Ordering::Relaxed) {
        return Err(MediaError::Cancelled);
    }
    let mut decoder = open_decoder(path)?;
    let orientation = decoder
        .orientation()
        .map_err(|error| MediaError::External(error.to_string()))?;
    let profile = decoder.icc_profile().unwrap_or_else(|error| {
        log::warn!(
            "Ignoring unreadable ICC profile in {}: {error}",
            path.display()
        );
        None
    });
    let mut image = DynamicImage::from_decoder(decoder)
        .map_err(|error| MediaError::External(error.to_string()))?;
    if cancelled.load(Ordering::Relaxed) {
        return Err(MediaError::Cancelled);
    }
    image.apply_orientation(orientation);
    let image = image.into_rgba8();
    if let Some(profile) = profile {
        match to_srgb(&image, &profile) {
            Ok(Some(converted)) => return Ok(converted),
            Ok(None) => (),
            Err(error) => log::warn!(
                "Ignoring invalid ICC profile in {}: {error}",
                path.display()
            ),
        }
    }
    Ok(image)
}

// The raster sampler expects sRGB. Convert before resizing, while leaving
// alpha untouched. Only apply profiles that describe the decoded RGB samples.
fn to_srgb(
    image: &image::RgbaImage,
    profile: &[u8],
) -> Result<Option<image::RgbaImage>, moxcms::CmsError> {
    use moxcms::{ColorProfile, DataColorSpace, Layout};
    let source = ColorProfile::new_from_slice(profile)?;
    if source.color_space != DataColorSpace::Rgb {
        return Ok(None);
    }
    let transform = source.create_transform_8bit(
        Layout::Rgba,
        &ColorProfile::new_srgb(),
        Layout::Rgba,
        Default::default(),
    )?;
    let mut output = image::RgbaImage::new(image.width(), image.height());
    transform.transform(image.as_raw(), output.as_mut())?;
    Ok(Some(output))
}

pub(super) fn rgba_frame(
    image: image::RgbaImage,
    cancelled: &AtomicBool,
) -> Result<Arc<VisualFrame>, MediaError> {
    if cancelled.load(Ordering::Relaxed) {
        return Err(MediaError::Cancelled);
    }
    Ok(Arc::new(VisualFrame::rgba(
        image.width(),
        image.height(),
        image.into_raw(),
    )))
}

pub(in crate::engine::input::visual) struct RasterDecodeSession {
    path: PathBuf,
    source_size: (u32, u32),
    source: Option<Arc<VisualFrame>>,
    cached: FrameCache<(u32, u32)>,
}

impl RasterDecodeSession {
    pub(in crate::engine::input::visual) fn new(path: PathBuf, source_size: (u32, u32)) -> Self {
        Self {
            path,
            source_size,
            source: None,
            cached: FrameCache::new(),
        }
    }

    pub(in crate::engine::input::visual) fn render(
        &mut self,
        size: RasterSize,
        cancelled: &AtomicBool,
    ) -> Result<Arc<VisualFrame>, MediaError> {
        if cancelled.load(Ordering::Relaxed) {
            return Err(MediaError::Cancelled);
        }
        let (width, height) = size
            .fit(self.source_size)
            .ok_or_else(|| MediaError::InvalidInput("Invalid image dimensions".into()))?;
        let source = match &self.source {
            Some(source) => source,
            None => self
                .source
                .insert(rgba_frame(decode_image(&self.path, cancelled)?, cancelled)?),
        };
        if (source.width, source.height) == (width, height) {
            return Ok(source.clone());
        }
        self.cached.get_or_render((width, height), |_| {
            let FrameData::Rgba(bytes) = &source.data else {
                unreachable!("raster source contains RGBA pixels");
            };
            let image = image::ImageBuffer::<image::Rgba<u8>, _>::from_raw(
                source.width,
                source.height,
                bytes.as_ref(),
            )
            .expect("decoded RGBA image dimensions");
            rgba_frame(resize(&image, width, height, cancelled)?, cancelled)
        })
    }
}

//! Raster and vector images, including directories of numbered frames.
mod raster;
mod resize;
mod sequence;
mod svg;

use std::{
    hash::{Hash, Hasher},
    sync::Arc,
};

use zerium_core::media::{MediaAsset, MediaKind};

use super::{DecodedFrame, FallbackPolicy, FrameContext, RasterSize, VisualFrame};
use crate::engine::input::{MediaError, MediaReader};

pub(in crate::engine::input) use self::{
    raster::probe as probe_raster,
    sequence::{directory_revision, probe as probe_sequence},
    svg::probe as probe_svg,
};

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct ImageSignature {
    asset: MediaAsset,
    pub(super) size: RasterSize,
}

impl Hash for ImageSignature {
    fn hash<H: Hasher>(&self, state: &mut H) {
        // A directory revision already fingerprints its files. Avoid walking
        // every filename on each frame lookup. Equality still checks the asset.
        self.asset.reader_id.hash(state);
        self.asset.path.hash(state);
        self.asset.revision.hash(state);
        self.size.hash(state);
        if let MediaKind::ImageSequence { frame_rate, .. } = self.asset.kind {
            frame_rate.hash(state);
        }
    }
}

impl ImageSignature {
    pub(super) fn new(
        asset: MediaAsset,
        displayed: RasterSize,
        target: RasterSize,
    ) -> Result<Self, MediaError> {
        let size = match (MediaReader::resolve(&asset.reader_id)?, &asset.kind) {
            (MediaReader::ImageSequence, MediaKind::ImageSequence { width, height, .. }) => {
                RasterSize {
                    width: *width,
                    height: *height,
                }
            }
            (MediaReader::Svg, MediaKind::Image { .. }) => displayed,
            (MediaReader::Raster, MediaKind::Image { width, height }) => {
                let bounds = RasterSize {
                    width: displayed.width.max(target.width),
                    height: displayed.height.max(target.height),
                };
                let (width, height) = bounds
                    .fit((*width, *height))
                    .ok_or_else(|| MediaError::InvalidInput("Invalid image dimensions".into()))?;
                RasterSize { width, height }
            }
            _ => {
                return Err(MediaError::Unsupported(
                    "This media reader does not support the requested image type".into(),
                ));
            }
        };
        Ok(Self { asset, size })
    }

    /// Reuse a nearby SVG raster during continuous resizing in the preview.
    pub(super) fn for_preview(self: &mut Arc<Self>) {
        if matches!(
            MediaReader::resolve(&self.asset.reader_id),
            Ok(MediaReader::Svg)
        ) {
            const STEP: u32 = 64;
            let size = RasterSize {
                width: self.size.width.next_multiple_of(STEP),
                height: self.size.height.next_multiple_of(STEP),
            };
            if self.size != size {
                Arc::make_mut(self).size = size;
            }
        }
    }

    pub(super) fn fallback(&self) -> FallbackPolicy<'_> {
        match self.asset.kind {
            MediaKind::ImageSequence { .. } => FallbackPolicy::NearestTime,
            _ => FallbackPolicy::NearestSize {
                asset: &self.asset,
                size: self.size,
            },
        }
    }
}

enum Still {
    Raster(Arc<VisualFrame>),
    Svg(Box<resvg::usvg::Tree>),
}

impl Still {
    fn open(asset: &MediaAsset, context: &FrameContext<'_>) -> Result<Self, MediaError> {
        match MediaReader::resolve(&asset.reader_id)? {
            MediaReader::Svg => Ok(Self::Svg(Box::new(svg::read_tree(&asset.path)?))),
            MediaReader::Raster => {
                let image = raster::decode_image(&asset.path, context.cancelled)?;
                Ok(Self::Raster(raster::rgba_frame(image, context.cancelled)?))
            }
            _ => Err(MediaError::Unsupported(
                "Expected a still image reader".into(),
            )),
        }
    }
}

#[derive(Default)]
pub(super) struct ImageProducer {
    original: Option<(MediaAsset, Still)>,
}

impl ImageProducer {
    pub(super) fn produce(
        &mut self,
        image: &ImageSignature,
        context: &FrameContext<'_>,
    ) -> Result<DecodedFrame, MediaError> {
        let asset = &image.asset;
        if self
            .original
            .as_ref()
            .is_some_and(|(current, _)| current != asset)
        {
            self.original = None;
        }
        if let MediaKind::ImageSequence {
            width,
            height,
            frame_rate,
            frames,
        } = &asset.kind
        {
            return sequence::decode_at(
                &asset.path,
                (*width, *height),
                *frame_rate,
                frames,
                context,
            );
        }
        context.still(|| {
            let original = match &mut self.original {
                Some((_, original)) => original,
                None => {
                    let original = Still::open(asset, context)?;
                    &mut self.original.insert((asset.clone(), original)).1
                }
            };
            match original {
                Still::Raster(source) => raster::render(source, image.size, context.cancelled),
                Still::Svg(tree) => svg::render(tree, image.size),
            }
        })
    }
}

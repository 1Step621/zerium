//! Pixel identity and scheduling policies for preview and export.

use std::sync::Arc;

use zerium_core::{
    media::{MediaAsset, MediaKind, MediaPlayback},
    plugin::TextureInput,
    project::{ProjectResolution, SampledProperties},
    time::Time,
};

use super::{
    RasterSize, image::ImageSignature, path::PathSignature, text::TextSignature,
    video::VideoSignature,
};
use crate::engine::input::MediaError;

/// Only values affecting the pixels belong in a source key.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(crate) enum FrameSource {
    Image(Arc<ImageSignature>),
    Video(Arc<VideoSignature>),
    Text(Arc<TextSignature>),
    Path(Arc<PathSignature>),
}

/// A generated image is a still at time zero.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(crate) struct FrameRequest {
    pub(crate) source: FrameSource,
    pub(crate) time: Time,
}

impl FrameRequest {
    /// Intrinsic pixel extent for layout before decoding or rasterizing a sample.
    pub(crate) fn size(&self) -> RasterSize {
        match &self.source {
            FrameSource::Image(image) => image.size,
            FrameSource::Video(video) => video.size(),
            FrameSource::Path(path) => path.size,
            FrameSource::Text(text) => text.size(),
        }
    }

    pub(crate) fn media(
        asset: MediaAsset,
        playback: MediaPlayback,
        local_time: Time,
        displayed: RasterSize,
        target: RasterSize,
    ) -> Result<Option<Self>, MediaError> {
        let time = match asset.kind {
            MediaKind::Image { .. } => Time::ZERO,
            MediaKind::Video { .. } | MediaKind::ImageSequence { .. } => {
                let Some(sample) = playback.sample(local_time, asset.duration) else {
                    return Ok(None);
                };
                sample.time
            }
            MediaKind::Audio { .. } => {
                return Err(MediaError::Unsupported(
                    "Audio media cannot supply visual frames".into(),
                ));
            }
        };
        let source = match asset.kind {
            MediaKind::Video { .. } => FrameSource::Video(Arc::new(VideoSignature::new(asset)?)),
            _ => FrameSource::Image(Arc::new(ImageSignature::new(asset, displayed, target)?)),
        };
        Ok(Some(Self { source, time }))
    }

    pub(crate) fn generated(
        input: &TextureInput,
        properties: &SampledProperties,
        label: &str,
        target: RasterSize,
        resolution: ProjectResolution,
    ) -> Result<Self, MediaError> {
        let source = match input {
            TextureInput::Path { path, style, .. } => FrameSource::Path(Arc::new(
                PathSignature::new(path, style, properties, target, resolution)?,
            )),
            TextureInput::Text { .. } | TextureInput::Number { .. } => FrameSource::Text(Arc::new(
                TextSignature::new(input, properties, label, target, resolution)?,
            )),
            _ => {
                return Err(MediaError::InvalidInput(
                    "expected a generated texture".into(),
                ));
            }
        };
        Ok(Self {
            source,
            time: Time::ZERO,
        })
    }

    pub(crate) fn for_preview(mut self) -> Self {
        if let FrameSource::Image(image) = &mut self.source {
            image.for_preview();
        }
        self
    }

    pub(crate) fn affinity<S: Clone>(&self, stream: &S) -> WorkerAffinity<S> {
        match self.source {
            FrameSource::Image(_) | FrameSource::Video(_) => WorkerAffinity::Stream(stream.clone()),
            FrameSource::Text(_) | FrameSource::Path(_) => WorkerAffinity::Shared,
        }
    }
}

/// Independent clocks keep their own seek state. Shared work rotates through
/// visible slots and keeps reusable resources between scenes.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(crate) enum WorkerAffinity<S> {
    Stream(S),
    Shared,
}

impl<S> WorkerAffinity<S> {
    pub(crate) fn is_shared(&self) -> bool {
        matches!(self, Self::Shared)
    }
}

pub(crate) enum FallbackPolicy<'a> {
    NearestTime,
    NearestSize {
        asset: &'a MediaAsset,
        size: RasterSize,
    },
    Previous,
}

impl FrameSource {
    pub(crate) fn fallback(&self) -> FallbackPolicy<'_> {
        match self {
            Self::Image(image) => image.fallback(),
            Self::Video(_) => FallbackPolicy::NearestTime,
            Self::Text(_) | Self::Path(_) => FallbackPolicy::Previous,
        }
    }
}

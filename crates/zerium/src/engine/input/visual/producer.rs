//! Resources owned by a preview worker or an export stream.
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use zerium_core::time::Time;

use super::{
    DecodedFrame, FrameCache, FrameRequest, FrameSource, VisualFrame, image::ImageProducer,
    path::PathProducer, text::TextProducer, video::VideoProducer,
};
use crate::engine::{GpuContext, input::MediaError};

/// Any producer can serve any source. Affinity only decides which state is reused.
pub(crate) struct FrameProducer {
    image: ImageProducer,
    video: VideoProducer,
    text: TextProducer,
    path: PathProducer,
    cache: FrameCache,
}

impl FrameProducer {
    pub(crate) fn new(cache: FrameCache) -> Self {
        Self {
            image: ImageProducer::default(),
            video: VideoProducer::default(),
            text: TextProducer::default(),
            path: PathProducer::default(),
            cache,
        }
    }

    pub(crate) fn produce(
        &mut self,
        request: &FrameRequest,
        gpu: Option<&GpuContext>,
        cancelled: &AtomicBool,
    ) -> Result<DecodedFrame, MediaError> {
        let context = FrameContext {
            request,
            gpu,
            cancelled,
            cache: &self.cache,
        };
        context.check_cancelled()?;
        let frame = match &request.source {
            FrameSource::Image(image) => self.image.produce(image, &context),
            FrameSource::Video(video) => self.video.produce(video, &context),
            FrameSource::Text(text) => self.text.produce(text, &context),
            FrameSource::Path(path) => self.path.produce(path, &context),
        }?;
        context.check_cancelled()?;
        Ok(frame)
    }
}

pub(super) struct FrameContext<'a> {
    request: &'a FrameRequest,
    pub(super) gpu: Option<&'a GpuContext>,
    pub(super) cancelled: &'a AtomicBool,
    cache: &'a FrameCache,
}

impl FrameContext<'_> {
    pub(super) fn check_cancelled(&self) -> Result<(), MediaError> {
        if self.cancelled.load(Ordering::Acquire) {
            return Err(MediaError::Cancelled);
        }
        Ok(())
    }

    pub(super) fn time(&self) -> Time {
        self.request.time
    }

    pub(super) fn still(
        &self,
        render: impl FnOnce() -> Result<Arc<VisualFrame>, MediaError>,
    ) -> Result<DecodedFrame, MediaError> {
        self.cached(Time::ZERO, render).map(DecodedFrame::still)
    }

    /// All samples inside the same presentation interval share one image.
    pub(super) fn cached(
        &self,
        presentation_time: Time,
        render: impl FnOnce() -> Result<Arc<VisualFrame>, MediaError>,
    ) -> Result<Arc<VisualFrame>, MediaError> {
        let key = FrameRequest {
            source: self.request.source.clone(),
            time: presentation_time,
        };
        self.cache.get_or_render(key, || {
            let frame = render()?;
            self.check_cancelled()?;
            Ok(frame)
        })
    }
}

//! Acquire sequence pixels only for native frame tasks reached during execution.
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, atomic::AtomicBool},
};

use super::{FrameInput, FrameStreamKey, RenderError, RenderNodeContent, RenderScene};
use crate::engine::input::{FrameCache, FrameProducer, VisualFrame, WorkerAffinity};

/// A cursor per independent clock, shared raster cache for generated images.
#[derive(Default)]
pub(crate) struct SampleFrames {
    cache: FrameCache,
    producers: HashMap<WorkerAffinity<Arc<FrameStreamKey>>, FrameProducer>,
}

impl SampleFrames {
    pub(crate) fn begin(&mut self, scene: &RenderScene) {
        if self.producers.is_empty() {
            return;
        }
        let active = scene
            .nodes
            .iter()
            .filter_map(|node| match &node.content {
                RenderNodeContent::Frame(FrameInput::Sampled { stream, request }) => {
                    Some(request.affinity(stream))
                }
                _ => None,
            })
            .collect::<HashSet<_>>();
        self.producers.retain(|key, _| active.contains(key));
    }

    pub(crate) fn resolve(
        &mut self,
        input: &FrameInput,
        cancelled: &AtomicBool,
    ) -> Result<Arc<VisualFrame>, RenderError> {
        match input {
            FrameInput::Ready(frame) => Ok(frame.clone()),
            FrameInput::Sampled { stream, request } => {
                let producer = self
                    .producers
                    .entry(request.affinity(stream))
                    .or_insert_with(|| FrameProducer::new(self.cache.clone()));
                Ok(producer.produce(request, None, cancelled)?.frame)
            }
        }
    }
}

//! Rank completed frames for a sample, including temporary images while seeking or editing.
use std::{collections::HashMap, sync::Arc};

use zerium_core::time::Time;

use crate::engine::{
    input::{DecodedFrame, FallbackPolicy, FrameRequest, FrameSource, VisualFrame},
    processing::visual::FrameStreamKey,
};

/// Samples of a temporal reduction share a producer but can show different images.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) struct Slot {
    pub(super) stream: FrameStreamKey,
    pub(super) index: usize,
}

pub(super) struct Sample {
    pub(super) slot: Slot,
    pub(super) request: FrameRequest,
    selected: Option<(FrameMatch, Arc<Candidate>)>,
}

/// A sample pins one actual frame, including the identity of its source when
/// showing a placeholder. Only an exact match satisfies the request.
pub(super) struct Candidate {
    pub(super) source: FrameSource,
    pub(super) decoded: DecodedFrame,
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum FrameMatch {
    Exact(Time, Time),
    Nearby(Time, Time),
    Resized(u64, u32, u32),
    Previous,
}

impl Candidate {
    fn rank(&self, request: &FrameRequest, same_slot: bool) -> Option<FrameMatch> {
        if self.source == request.source {
            let start = self.decoded.presentation_time;
            let distance = (start - request.time).abs();
            if self.decoded.covers(request.time) {
                return Some(FrameMatch::Exact(distance, start));
            }
            return matches!(request.source.fallback(), FallbackPolicy::NearestTime)
                .then_some(FrameMatch::Nearby(distance, start));
        }

        match (self.source.fallback(), request.source.fallback()) {
            (
                FallbackPolicy::NearestSize { asset: old, size },
                FallbackPolicy::NearestSize {
                    asset,
                    size: target,
                },
            ) if old == asset => {
                let distance = u64::from(size.width.abs_diff(target.width))
                    + u64::from(size.height.abs_diff(target.height));
                Some(FrameMatch::Resized(distance, size.width, size.height))
            }
            (FallbackPolicy::Previous, FallbackPolicy::Previous) if same_slot => {
                Some(FrameMatch::Previous)
            }
            _ => None,
        }
    }
}

impl Sample {
    pub(super) fn new(slot: Slot, request: FrameRequest) -> Self {
        Self {
            slot,
            request,
            selected: None,
        }
    }

    pub(super) fn pixels(&self) -> Option<Arc<VisualFrame>> {
        self.selected
            .as_ref()
            .map(|(_, frame)| frame.decoded.frame.clone())
    }

    pub(super) fn clear(&mut self) {
        self.selected = None;
    }

    pub(super) fn exact(&self) -> bool {
        matches!(self.selected, Some((FrameMatch::Exact(..), _)))
    }

    pub(super) fn offer(&mut self, frame: &Arc<Candidate>, same_slot: bool) -> bool {
        let Some(rank) = frame.rank(&self.request, same_slot) else {
            return false;
        };
        if let Some((current, old)) = &self.selected {
            // Keep a stable pixel identity for ties. A previous edit is the
            // exception: the most recent completion is the best placeholder.
            if *current < rank
                || (*current == rank && rank != FrameMatch::Previous)
                || Arc::ptr_eq(old, frame)
            {
                return false;
            }
        }
        self.selected = Some((rank, frame.clone()));
        true
    }
}

/// A temporary index of the last evaluation's selections. Drop it as soon as
/// the new scene has picked its frames, releasing all unused pixels.
#[derive(Default)]
pub(super) struct PreviousFrames {
    sources: HashMap<FrameSource, Vec<Arc<Candidate>>>,
    slots: HashMap<Slot, Arc<Candidate>>,
}

impl PreviousFrames {
    pub(super) fn clear(&mut self) {
        self.sources.clear();
        self.slots.clear();
    }

    pub(super) fn insert(&mut self, sample: Sample) {
        let Some((_, frame)) = sample.selected else {
            return;
        };
        let frames = self.sources.entry(frame.source.clone()).or_default();
        if !frames.iter().any(|other| Arc::ptr_eq(other, &frame)) {
            frames.push(frame.clone());
        }
        if matches!(frame.source.fallback(), FallbackPolicy::Previous) {
            self.slots.insert(sample.slot, frame);
        }
    }

    pub(super) fn select(&self, sample: &mut Sample) {
        if let Some(frames) = self.sources.get(&sample.request.source) {
            for frame in frames {
                sample.offer(frame, false);
            }
            return;
        }
        match sample.request.source.fallback() {
            FallbackPolicy::NearestTime => {}
            FallbackPolicy::NearestSize { .. } => {
                for frame in self.sources.values().flatten() {
                    sample.offer(frame, false);
                }
            }
            FallbackPolicy::Previous => {
                if let Some(frame) = self.slots.get(&sample.slot) {
                    sample.offer(frame, true);
                }
            }
        }
    }
}

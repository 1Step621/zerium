//! Demand, cache selection and publication policy, independent of decoder threads.
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use zerium_core::{media::MediaKind, time::Time};

use crate::{
    app::preview::PreviewFrameStatus,
    engine::{
        input::{DecodedFrame, FrameRequest, FrameSource, MediaError, VisualFrame},
        processing::visual::DecodeStreamKey,
    },
};

enum FrameFailure {
    /// A completed decode returned no interval covering the requested time.
    NoCoverage,
    Decode(MediaError),
}

pub(crate) struct FrameDemand {
    ready_frames: HashMap<FrameSource, Vec<DecodedFrame>>,
    requested_frames: HashMap<DecodeStreamKey, Vec<FrameRequest>>,
    last_presented_frames: HashMap<DecodeStreamKey, HashMap<FrameRequest, Arc<VisualFrame>>>,
    failed_frames: HashMap<FrameRequest, FrameFailure>,
    notifications: Vec<String>,
    revision: u64,
}

impl FrameDemand {
    pub(crate) fn new() -> Self {
        Self {
            ready_frames: HashMap::new(),
            requested_frames: HashMap::new(),
            last_presented_frames: HashMap::new(),
            failed_frames: HashMap::new(),
            notifications: Vec::new(),
            revision: 0,
        }
    }

    pub(crate) fn begin_frame_demand(&mut self) {
        self.requested_frames.clear();
    }

    pub(crate) fn request_frame(
        &mut self,
        stream: DecodeStreamKey,
        request: FrameRequest,
    ) -> Option<Arc<VisualFrame>> {
        let requests = self.requested_frames.entry(stream.clone()).or_default();
        if !requests.contains(&request) {
            requests.push(request.clone());
        }
        let frame = self
            .frame_candidate(&request)
            .map(|(_, ready)| ready.frame.clone());
        let presented = self.last_presented_frames.entry(stream).or_default();
        let Some(frame) = frame else {
            if presented.remove(&request).is_some() {
                self.revision = self.revision.saturating_add(1);
            }
            return None;
        };
        let changed = presented
            .get(&request)
            .is_none_or(|presented| !Arc::ptr_eq(presented, &frame));
        presented.insert(request, frame.clone());
        if changed {
            self.revision = self.revision.saturating_add(1);
        }
        Some(frame)
    }

    pub(crate) fn needs_redraw(&self) -> bool {
        self.requested_frames.iter().any(|(stream, requests)| {
            requests.iter().any(|request| {
                let presented = self
                    .last_presented_frames
                    .get(stream)
                    .and_then(|frames| frames.get(request));
                match self.frame_candidate(request) {
                    Some((_, ready)) => {
                        presented.is_none_or(|presented| !Arc::ptr_eq(presented, &ready.frame))
                    }
                    None => presented.is_some(),
                }
            })
        })
    }

    fn frame_for(&self, request: &FrameRequest) -> Option<(&FrameSource, &DecodedFrame)> {
        let (source, frames) = self.ready_frames.get_key_value(&request.source)?;
        let time = request.time;
        let ready = frames.iter().min_by_key(|ready| {
            (
                !ready.covers(time),
                (ready.presentation_time - time).abs(),
                ready.presentation_time,
            )
        })?;
        Some((source, ready))
    }

    fn frame_candidate(&self, request: &FrameRequest) -> Option<(&FrameSource, &DecodedFrame)> {
        if let Some(ready) = self.frame_for(request) {
            return Some(ready);
        }
        let source = &request.source;
        let time = request.time;
        let MediaKind::Image { .. } = source.asset.kind else {
            return None;
        };
        // A still image remains usable while its new raster size is prepared.
        // Decode scheduling still requires an exact size through frame_for().
        self.ready_frames
            .iter()
            .filter(|(candidate, _)| candidate.asset == source.asset)
            .flat_map(|(candidate, frames)| frames.iter().map(move |ready| (candidate, ready)))
            .min_by_key(|(candidate, ready)| {
                (
                    !ready.covers(time),
                    (ready.presentation_time - time).abs(),
                    u64::from(candidate.size.max_width.abs_diff(source.size.max_width))
                        + u64::from(candidate.size.max_height.abs_diff(source.size.max_height)),
                    candidate.size.max_width,
                    candidate.size.max_height,
                )
            })
    }

    fn retain_demanded_frames(&mut self) {
        // Keep only the candidate for each visible request, including a fallback
        // while decoding. Temporal effects can demand several times per stream.
        let mut retained = HashMap::<FrameSource, HashSet<Time>>::new();
        for request in self.requested_frames.values().flatten() {
            if let Some((candidate, ready)) = self.frame_candidate(request) {
                retained
                    .entry(candidate.clone())
                    .or_default()
                    .insert(ready.presentation_time);
            }
        }
        self.ready_frames.retain(|sequence, frames| {
            let Some(times) = retained.get(sequence) else {
                return false;
            };
            frames.retain(|ready| times.contains(&ready.presentation_time));
            !frames.is_empty()
        });
    }

    pub(crate) fn finish(&mut self) -> HashSet<DecodeStreamKey> {
        let active_streams = self
            .requested_frames
            .keys()
            .cloned()
            .collect::<HashSet<_>>();
        self.last_presented_frames.retain(|stream, frames| {
            let Some(requests) = self.requested_frames.get(stream) else {
                return false;
            };
            frames.retain(|request, _| requests.contains(request));
            !frames.is_empty()
        });
        let wanted = self
            .requested_frames
            .values()
            .flatten()
            .collect::<HashSet<_>>();
        self.failed_frames.retain(|key, _| wanted.contains(key));
        for requests in self.requested_frames.values_mut() {
            requests.sort_by_key(|request| request.time);
        }

        self.retain_demanded_frames();
        active_streams
    }

    pub(crate) fn snapshot(&mut self) -> PreviewFrameStatus {
        // Derive status from current demand. Another source succeeding must not
        // clear this source's failure, and unused failures must leave the UI.
        let error = self
            .requested_frames
            .values()
            .flatten()
            .filter_map(|request| match self.failed_frames.get(request) {
                Some(FrameFailure::Decode(error)) => Some(error.to_string()),
                _ => None,
            })
            // Keep the displayed message deterministic when multiple sources fail.
            .min();
        PreviewFrameStatus {
            revision: self.revision,
            error,
            notifications: std::mem::take(&mut self.notifications),
        }
    }

    pub(crate) fn next_request(&self, stream: &DecodeStreamKey) -> Option<FrameRequest> {
        self.requested_frames
            .get(stream)
            .and_then(|requests| {
                requests.iter().find(|request| {
                    !self
                        .frame_for(request)
                        .is_some_and(|(_, ready)| ready.covers(request.time))
                        && !self.failed_frames.contains_key(*request)
                })
            })
            .cloned()
    }

    pub(crate) fn publish(
        &mut self,
        stream: &DecodeStreamKey,
        request: FrameRequest,
        result: Result<DecodedFrame, MediaError>,
    ) {
        let current = self
            .requested_frames
            .get(stream)
            .is_some_and(|requests| requests.contains(&request));
        match result {
            Err(MediaError::Cancelled) => {}
            Ok(decoded) => {
                let covers = decoded.covers(request.time);
                // Streams share ready pixels. One decoded interval can satisfy
                // several failed source times, not just this worker's request.
                self.failed_frames.retain(|failed, _| {
                    failed.source != request.source || !decoded.covers(failed.time)
                });
                let frames = self.ready_frames.entry(request.source.clone()).or_default();
                frames.retain(|ready| ready.presentation_time != decoded.presentation_time);
                frames.push(decoded);
                self.retain_demanded_frames();
                if !covers {
                    self.failed_frames.insert(request, FrameFailure::NoCoverage);
                }
            }
            Err(error) => {
                // Another stream may already have supplied the requested image
                // while this worker was decoding. A late failure cannot undo it.
                if self
                    .frame_for(&request)
                    .is_some_and(|(_, ready)| ready.covers(request.time))
                {
                    return;
                }
                if current {
                    self.notifications
                        .push(format!("Failed to load media frame: {error}"));
                }
                self.failed_frames
                    .insert(request, FrameFailure::Decode(error));
            }
        }
    }

    pub(crate) fn reset(&mut self) {
        self.ready_frames.clear();
        self.requested_frames.clear();
        self.last_presented_frames.clear();
        self.failed_frames.clear();
        self.notifications.clear();
        self.revision = self.revision.saturating_add(1);
    }
}

//! Visible requests and the pixels selected for them, independent of worker lifetime.
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use super::{
    PreviewFrameStatus, WorkerKey,
    selection::{Candidate, PreviousFrames, Sample, Slot},
};
use crate::engine::{
    input::{DecodedFrame, FrameRequest, MediaError, VisualFrame},
    processing::visual::{FrameStreamKey, RenderError},
};

/// One job can serve several consumers. The original slots let a result that
/// arrives after an edit serve as a placeholder only for those consumers.
pub(super) struct Job {
    pub(super) request: FrameRequest,
    slots: HashSet<Slot>,
}

enum Failure {
    NoCoverage,
    Production(RenderError),
}

#[derive(Default)]
pub(super) struct FrameDemand {
    samples: HashMap<WorkerKey, Vec<Sample>>,
    counts: HashMap<FrameStreamKey, usize>,
    previous: PreviousFrames,
    failures: HashMap<FrameRequest, Failure>,
    notifications: Vec<String>,
    revision: u64,
    pub(super) dirty: bool,
}

impl FrameDemand {
    pub(super) fn begin(&mut self) {
        for sample in self.samples.drain().flat_map(|(_, samples)| samples) {
            self.previous.insert(sample);
        }
        self.counts.clear();
        self.dirty = false;
    }

    pub(super) fn request(
        &mut self,
        stream: FrameStreamKey,
        request: FrameRequest,
    ) -> Option<Arc<VisualFrame>> {
        let key = request.affinity(&stream);
        let count = self.counts.entry(stream.clone()).or_default();
        let slot = Slot {
            stream,
            index: *count,
        };
        *count += 1;
        let mut sample = Sample::new(slot, request);
        if !matches!(
            self.failures.get(&sample.request),
            Some(Failure::Production(_))
        ) {
            self.previous.select(&mut sample);
        }
        let pixels = sample.pixels();
        self.samples.entry(key).or_default().push(sample);
        pixels
    }

    pub(super) fn finish(&mut self) {
        let wanted = self
            .samples
            .values()
            .flatten()
            .map(|s| &s.request)
            .collect::<HashSet<_>>();
        self.failures.retain(|key, _| wanted.contains(key));
        self.previous.clear();
    }

    pub(super) fn uses(&self, key: &WorkerKey) -> bool {
        self.samples.contains_key(key)
    }

    pub(super) fn affinities(&self) -> impl Iterator<Item = &WorkerKey> {
        self.samples.keys()
    }

    pub(super) fn next_job(
        &self,
        key: &WorkerKey,
        cursor: &mut usize,
        pending: &HashSet<FrameRequest>,
    ) -> Option<Job> {
        let samples = self.samples.get(key)?;
        // Decoders consume source-time order from the scene. Shared producers
        // rotate through slots so continuously changing inputs all make progress.
        for _ in 0..samples.len() {
            let index = *cursor % samples.len();
            *cursor = index + 1;
            let request = &samples[index].request;
            if samples[index].exact()
                || self.failures.contains_key(request)
                || pending.contains(request)
            {
                continue;
            }
            let slots = samples
                .iter()
                .filter(|sample| sample.request == *request)
                .map(|sample| sample.slot.clone())
                .collect();
            return Some(Job {
                request: request.clone(),
                slots,
            });
        }
        None
    }

    pub(super) fn publish(&mut self, job: Job, result: Result<DecodedFrame, RenderError>) {
        let request = job.request;
        let needed = self
            .samples
            .values()
            .flatten()
            .any(|s| s.request == request && !s.exact());
        let changed = match result {
            Err(RenderError::Input(MediaError::Cancelled)) => return,
            Err(_) if !needed => return,
            Err(error) => {
                // A failed request must not keep displaying a previous edit.
                for sample in self.samples.values_mut().flatten() {
                    if sample.request == request && !sample.exact() {
                        sample.clear();
                    }
                }
                self.notifications
                    .push(format!("Failed to prepare preview frame: {error}"));
                self.failures.insert(request, Failure::Production(error));
                true
            }
            Ok(decoded) => {
                self.failures.retain(|failed, _| {
                    failed.source != request.source || !decoded.covers(failed.time)
                });
                if needed && !decoded.covers(request.time) {
                    self.failures.insert(request.clone(), Failure::NoCoverage);
                }
                let frame = Arc::new(Candidate {
                    source: request.source,
                    decoded,
                });
                let mut changed = false;
                for sample in self.samples.values_mut().flatten() {
                    // A single presentation interval can serve several times and streams.
                    if !matches!(
                        self.failures.get(&sample.request),
                        Some(Failure::Production(_))
                    ) {
                        changed |= sample.offer(&frame, job.slots.contains(&sample.slot));
                    }
                }
                changed
            }
        };
        if changed {
            self.dirty = true;
            self.revision = self.revision.wrapping_add(1);
        }
    }

    pub(super) fn snapshot(&mut self) -> PreviewFrameStatus {
        let error = self
            .failures
            .values()
            .filter_map(|failure| match failure {
                Failure::NoCoverage => None,
                Failure::Production(error) => Some(error.to_string()),
            })
            .min();
        PreviewFrameStatus {
            revision: self.revision,
            error,
            notifications: std::mem::take(&mut self.notifications),
        }
    }

    pub(super) fn reset(&mut self) {
        *self = Self {
            revision: self.revision.wrapping_add(1),
            ..Self::default()
        };
    }
}

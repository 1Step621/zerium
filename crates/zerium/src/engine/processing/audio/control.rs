//! Control values of the clips, evaluated per frame and interpolated per sample.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    ops::Range,
    sync::Arc,
};

use zerium_core::{
    media::SampleClock,
    project::{AudioClipId, AudioTimelineSnapshot, EvaluatedAudioGain},
    time::Frame,
};

use crate::engine::processing::CalculationPolicy;

use super::AudioTimelineError;

/// The evaluated control values of one authored frame.
struct FrameGains {
    frame: Frame,
    requested: HashSet<AudioClipId>,
    values: Arc<HashMap<AudioClipId, EvaluatedAudioGain>>,
}

/// The control ramp of one clip between two authored frames.
pub(super) struct RampSegment {
    pub(super) samples: Range<Frame>,
    frame_samples: Range<Frame>,
    left: f32,
    right: f32,
}

impl RampSegment {
    /// The gain at a sample, interpolated between the two frames.
    pub(super) fn value_at(&self, sample: Frame) -> f32 {
        let t = (sample - self.frame_samples.start).get() as f64
            / (self.frame_samples.end - self.frame_samples.start).get() as f64;
        (f64::from(self.left) + (f64::from(self.right) - f64::from(self.left)) * t) as f32
    }
}

/// Evaluated control values, cached per authored frame.
pub(super) struct ControlRampCache {
    frames: VecDeque<FrameGains>,
    policy: CalculationPolicy,
}

impl ControlRampCache {
    pub(super) fn new(policy: CalculationPolicy) -> Self {
        Self {
            frames: VecDeque::new(),
            policy,
        }
    }

    pub(super) fn clear(&mut self) {
        self.frames.clear();
    }

    /// The ramps of the requested clips over the sample range.
    ///
    /// Adjacent authored frames are shared across render blocks. Requested IDs
    /// are tracked as well, so newly active streams can join a cached frame on
    /// demand.
    pub(super) fn ramps(
        &mut self,
        timeline: &AudioTimelineSnapshot,
        range: Range<Frame>,
        clock: SampleClock,
        requested: &HashSet<AudioClipId>,
    ) -> Result<HashMap<AudioClipId, Vec<RampSegment>>, AudioTimelineError> {
        let mut clips: HashMap<AudioClipId, Vec<RampSegment>> = HashMap::new();
        if requested.is_empty() {
            return Ok(clips);
        }
        let mut sample = range.start;
        while sample < range.end {
            let frame = clock
                .frame_at_sample(sample)
                .expect("audio sample rate is positive");
            let next = Frame::new(
                frame
                    .get()
                    .checked_add(1)
                    .ok_or(AudioTimelineError::RangeTooLarge)?,
            );
            let boundary = clock.sample_boundary(frame);
            let next_boundary = clock.sample_boundary(next);
            let end = range.end.min(next_boundary);
            let left = self.frame_gains(timeline, frame, requested);
            // Only an output present on the left contributes to this interval.
            // A clip's final frame holds its last gain instead of fading to silence.
            let interpolated = if end - Frame::ONE > boundary {
                left.keys()
                    .filter(|id| requested.contains(id))
                    .cloned()
                    .collect()
            } else {
                HashSet::new()
            };
            let right = self.frame_gains(timeline, next, &interpolated);
            for (id, gain) in left.iter().filter(|(id, _)| requested.contains(id)) {
                let next_gain = right
                    .get(id)
                    .filter(|_| interpolated.contains(id))
                    .unwrap_or(gain);
                if let (CalculationPolicy::Report, Some(error)) = (
                    self.policy,
                    gain.diagnostic.as_ref().or(next_gain.diagnostic.as_ref()),
                ) {
                    return Err(AudioTimelineError::Calculation(Box::new(error.clone())));
                }
                clips.entry(id.clone()).or_default().push(RampSegment {
                    samples: sample..end,
                    frame_samples: boundary..next_boundary,
                    left: gain.value,
                    right: next_gain.value,
                });
            }
            sample = end;
        }
        Ok(clips)
    }

    fn frame_gains(
        &mut self,
        timeline: &AudioTimelineSnapshot,
        frame: Frame,
        requested: &HashSet<AudioClipId>,
    ) -> Arc<HashMap<AudioClipId, EvaluatedAudioGain>> {
        let index = if let Some(index) = self.frames.iter().position(|entry| entry.frame == frame) {
            index
        } else {
            if self.frames.len() == 2 {
                self.frames.pop_front();
            }
            self.frames.push_back(FrameGains {
                frame,
                requested: HashSet::new(),
                values: Arc::default(),
            });
            self.frames.len() - 1
        };
        let entry = &mut self.frames[index];
        let missing: HashSet<_> = requested.difference(&entry.requested).cloned().collect();
        if !missing.is_empty() {
            Arc::make_mut(&mut entry.values).extend(timeline.gains_at_frame(frame, &missing));
            entry.requested.extend(missing);
        }
        entry.values.clone()
    }
}

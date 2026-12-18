//! Timeline audio mixing and metering.
mod error;
pub(crate) use error::AudioTimelineError;
mod clip;
mod control;
pub(crate) mod metering;

use std::{collections::HashSet, ops::Range};

use zerium_core::{
    media::SampleClock,
    project::AudioTimelineSnapshot,
    time::{Frame, FrameRate},
};

use self::{clip::AudioClip, control::ControlRampCache};
use crate::engine::{input::AudioFormat, processing::CalculationPolicy};

/// The audio speed relative to the timeline, as a plain multiplier.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PlaybackRate(u32);

impl PlaybackRate {
    pub(crate) const NORMAL: Self = Self(1);
    pub(crate) const DOUBLE: Self = Self(2);

    pub(crate) fn multiplier(self) -> u32 {
        self.0
    }

    fn frame_rate(self, rate: FrameRate) -> Result<FrameRate, AudioTimelineError> {
        rate.scaled_by(self.multiplier())
            .ok_or(AudioTimelineError::RangeTooLarge)
    }
}

/// One timeline and its streaming state for playback, metering, or export.
pub(crate) struct AudioTimelineGraph {
    timeline: AudioTimelineSnapshot,
    format: AudioFormat,
    playback_rate: PlaybackRate,
    clock: SampleClock,
    clips: Vec<AudioClip>,
    active: ActiveClips,
    controls: ControlRampCache,
}

impl AudioTimelineGraph {
    pub(crate) fn new(
        timeline: AudioTimelineSnapshot,
        format: AudioFormat,
        calculation_policy: CalculationPolicy,
    ) -> Result<Self, AudioTimelineError> {
        Self::with_playback_rate(timeline, format, calculation_policy, PlaybackRate::NORMAL)
    }

    pub(crate) fn with_playback_rate(
        timeline: AudioTimelineSnapshot,
        format: AudioFormat,
        calculation_policy: CalculationPolicy,
        playback_rate: PlaybackRate,
    ) -> Result<Self, AudioTimelineError> {
        let clock = SampleClock::new(
            playback_rate.frame_rate(timeline.frame_rate())?,
            format.sample_rate,
        );
        let mut clips = Vec::new();
        AudioClip::schedule(&mut clips, &timeline, clock, format)?;
        Ok(Self {
            timeline,
            format,
            playback_rate,
            clock,
            clips,
            active: ActiveClips::default(),
            controls: ControlRampCache::new(calculation_policy),
        })
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.clips.is_empty()
    }

    /// Refresh both decoder sources and control values. Callers never need to
    /// determine whether a timeline edit requires rebuilding the mixer.
    pub(crate) fn update_timeline(
        &mut self,
        timeline: AudioTimelineSnapshot,
    ) -> Result<(), AudioTimelineError> {
        if self.timeline.same_content(&timeline) {
            return Ok(());
        }
        if self.timeline.frame_rate() != timeline.frame_rate()
            || self.timeline.sources() != timeline.sources()
        {
            let rate = self.playback_rate.frame_rate(timeline.frame_rate())?;
            let clock = SampleClock::new(rate, self.format.sample_rate);
            AudioClip::schedule(&mut self.clips, &timeline, clock, self.format)?;
            self.clock = clock;
            self.active = ActiveClips::default();
        }
        self.controls.clear();
        self.timeline = timeline;
        Ok(())
    }

    /// Render the samples that belong to one authored frame.
    pub(crate) fn render_frame(&mut self, frame: Frame) -> Result<Vec<f32>, AudioTimelineError> {
        let clock = self.clock;
        let start = clock.sample_boundary(frame);
        let end = clock.sample_boundary(frame.saturating_add(Frame::ONE));
        let count =
            usize::try_from((end - start).get()).map_err(|_| AudioTimelineError::RangeTooLarge)?;
        self.render(start, count)
    }

    /// Render a block of samples that starts at the authored frame.
    fn render_block(
        &mut self,
        frame: Frame,
        sample_frames: usize,
    ) -> Result<Vec<f32>, AudioTimelineError> {
        let start = self.clock.sample_boundary(frame);
        self.render(start, sample_frames)
    }

    pub(crate) fn render(
        &mut self,
        block_start: Frame,
        frame_count: usize,
    ) -> Result<Vec<f32>, AudioTimelineError> {
        if frame_count == 0 {
            return Ok(Vec::new());
        }
        let block_end = block_start
            .checked_add(Frame::new(frame_count as u64))
            .ok_or(AudioTimelineError::RangeTooLarge)?;
        let block = block_start..block_end;
        let active = self.active.overlapping(&self.clips, &block);
        let channels = usize::from(self.format.channels);
        let sample_count = frame_count
            .checked_mul(channels)
            .ok_or(AudioTimelineError::RangeTooLarge)?;
        let mut mix = vec![0.; sample_count];
        let requested = active
            .iter()
            .map(|&index| self.clips[index].id.clone())
            .collect::<HashSet<_>>();
        let ramps = self
            .controls
            .ramps(&self.timeline, block.clone(), self.clock, &requested)?;
        for &index in active {
            let clip = &mut self.clips[index];
            let ramp = ramps
                .get(&clip.id)
                .ok_or_else(|| AudioTimelineError::MissingGain {
                    clip: clip.id.clone(),
                    sample: block_start.max(clip.samples.start),
                })?;
            clip.mix_into(&mut mix, &block, self.playback_rate, ramp)?;
        }
        for sample in &mut mix {
            *sample = sample.clamp(-1., 1.);
        }
        Ok(mix)
    }
}

/// Cursor into clips ordered by start sample. A seek restarts the scan.
#[derive(Default)]
struct ActiveClips {
    indices: Vec<usize>,
    next: usize,
    previous_end: Option<Frame>,
}

impl ActiveClips {
    fn overlapping(&mut self, clips: &[AudioClip], block: &Range<Frame>) -> &[usize] {
        if self.previous_end != Some(block.start) {
            self.indices.clear();
            self.next = 0;
        }
        self.indices
            .retain(|&index| clips[index].samples.end > block.start);
        while self.next < clips.len() && clips[self.next].samples.start < block.end {
            if clips[self.next].samples.end > block.start {
                self.indices.push(self.next);
            }
            self.next += 1;
        }
        self.previous_end = Some(block.end);
        &self.indices
    }
}

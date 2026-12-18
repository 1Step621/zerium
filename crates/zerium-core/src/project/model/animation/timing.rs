//! Integer authored clocks and continuous playback sampling.
use std::ops::RangeInclusive;

use num_rational::Ratio;
use serde::{Deserialize, Serialize};

use crate::time::{Frame, FrameRate, Time};

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum RepeatMode {
    #[default]
    None,
    Loop,
    PingPong,
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
pub struct AnimationRepeat {
    mode: RepeatMode,
    period: Frame,
    phase_frames: Frame,
}

impl<'de> Deserialize<'de> for AnimationRepeat {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Settings {
            mode: RepeatMode,
            period: Frame,
            phase_frames: Frame,
        }

        let settings = Settings::deserialize(deserializer)?;
        let repeat = Self::new(settings.mode, settings.period, settings.phase_frames);
        if repeat.period != settings.period || repeat.phase_frames != settings.phase_frames {
            return Err(serde::de::Error::custom(
                "invalid animation repeat frame settings",
            ));
        }
        Ok(repeat)
    }
}

impl AnimationRepeat {
    /// Phase is an integer frame offset. Ping-pong periods round up to an
    /// even frame count so both turnaround keys occupy whole frames.
    pub fn new(mode: RepeatMode, period: Frame, phase: Frame) -> Self {
        let period = period.clamp(Frame::ONE, Frame::MAX_POSITION);
        let period = match (mode, period.get() % 2) {
            (RepeatMode::PingPong, 1) if period == Frame::MAX_POSITION => period - Frame::ONE,
            (RepeatMode::PingPong, 1) => period + Frame::ONE,
            _ => period,
        };
        Self {
            mode,
            period,
            phase_frames: phase.rem_euclid(period),
        }
    }

    pub fn with_mode(self, mode: RepeatMode) -> Self {
        Self::new(mode, self.period, self.phase_frames)
    }

    pub fn mode(self) -> RepeatMode {
        self.mode
    }

    pub fn period(self) -> Frame {
        self.period
    }

    pub fn phase(self) -> Frame {
        self.phase_frames
    }

    pub(crate) fn pattern_span(self, duration: Frame) -> Frame {
        match self.mode {
            RepeatMode::None => (duration - Frame::ONE).max(Frame::ONE),
            RepeatMode::Loop => self.period,
            RepeatMode::PingPong => self.period / 2,
        }
    }

    pub(crate) fn shifted(self, frames: Frame) -> Self {
        Self::new(
            self.mode,
            self.period,
            (self.phase_frames + frames).rem_euclid(self.period),
        )
    }

    pub(crate) fn scaled(self, numerator: Frame, denominator: Frame) -> Self {
        let period = scale_frames(self.period, numerator, denominator).max(Frame::ONE);
        let repeat = Self::new(self.mode, period, Frame::ZERO);
        let phase = scale_frames(self.phase_frames, repeat.period, self.period);
        Self::new(self.mode, repeat.period, phase)
    }
}

/// Round a rational frame conversion without passing authored times through floats.
pub(crate) fn scale_frames(value: Frame, numerator: Frame, denominator: Frame) -> Frame {
    let factor = Ratio::new(numerator.get(), denominator.get());
    let scaled = value
        .get()
        .checked_mul(*factor.numer())
        .unwrap_or(Frame::MAX_POSITION.get());
    let position = Ratio::new(scaled, *factor.denom()).round().to_integer();
    Frame::new(position.min(Frame::MAX_POSITION.get()))
}

/// The authored forward pattern uses integer frames. Playback can sample any
/// continuous time, including the return leg of a ping-pong cycle.
#[derive(Clone, Copy, Debug)]
pub struct AnimationClock {
    origin: Frame,
    frame_rate: FrameRate,
    span: Frame,
    repeat: AnimationRepeat,
}

impl AnimationClock {
    pub(crate) fn new(
        start: Frame,
        track: &crate::project::animation::ScalarTrack,
        frame_rate: FrameRate,
    ) -> Self {
        let repeat = track.repeat();
        let origin = match repeat.mode {
            RepeatMode::None => start,
            RepeatMode::Loop | RepeatMode::PingPong => start - repeat.phase_frames,
        };
        Self {
            origin,
            frame_rate,
            span: track.span(),
            repeat,
        }
    }

    pub fn start_time(self) -> Time {
        Time::from_frame(self.origin, self.frame_rate)
    }

    pub fn span(self) -> Time {
        Time::from_frame(self.span, self.frame_rate)
    }

    /// Map a timeline frame into the authored pattern, clamping at its endpoints.
    pub fn pattern_frame_at(self, frame: Frame) -> Frame {
        let local = frame - self.origin;
        local.clamp(Frame::ZERO, self.span)
    }

    pub fn frame_at_progress(self, progress: f64) -> Frame {
        Frame::new((self.span.get() as f64 * progress.clamp(0., 1.)).round() as u64)
    }

    pub fn local_time_at(self, time: Time) -> Time {
        let local = time - self.start_time();
        let span = self.span();
        match self.repeat.mode {
            RepeatMode::None => local.clamp(Time::ZERO, span),
            RepeatMode::Loop => local.rem_euclid(span),
            RepeatMode::PingPong => {
                let local = local.rem_euclid(Time::from_frame(self.repeat.period, self.frame_rate));
                local.min(span * 2. - local)
            }
        }
    }

    /// Editing and key selection use exact integer frame positions.
    pub fn local_frame_at(self, frame: Frame) -> Frame {
        let local = frame - self.origin;
        let span = self.span;
        match self.repeat.mode {
            RepeatMode::None => local.clamp(Frame::ZERO, span),
            RepeatMode::Loop => local.rem_euclid(span),
            RepeatMode::PingPong => {
                let local = local.rem_euclid(self.repeat.period);
                local.min(span * 2 - local)
            }
        }
    }

    /// One forward series and, for interior ping-pong keys, one return series.
    /// Keep the cycle count symbolic so large ranges can be sampled lazily.
    fn occurrence_series(
        self,
        frame: Frame,
        start: Frame,
        end: Frame,
    ) -> Vec<(Frame, Frame, i128)> {
        if start > end {
            return Vec::new();
        }
        let forward = self.key_frame_at(frame);
        if self.repeat.mode == RepeatMode::None {
            return if (start..=end).contains(&forward) {
                vec![(forward, Frame::ZERO, 1)]
            } else {
                Vec::new()
            };
        }

        let period = self.repeat.period;
        let mut series = Vec::new();
        let mut add_series = |origin: Frame| {
            // Ceiling division also handles cycles before the pattern origin.
            let first = -(origin - start).get().div_euclid(period.get());
            let last = (end - origin).get().div_euclid(period.get());
            if first <= last {
                series.push((origin + period * first, period, last - first + 1));
            }
        };
        add_series(forward);
        if self.repeat.mode == RepeatMode::PingPong && frame > Frame::ZERO && frame < self.span {
            add_series(self.origin + period - frame);
        }
        series
    }

    pub fn occurrences(
        self,
        frame: Frame,
        start: Frame,
        end: Frame,
    ) -> impl Iterator<Item = Frame> {
        self.occurrence_series(frame, start, end)
            .into_iter()
            .flat_map(|(first, period, count)| (0..count).map(move |cycle| first + period * cycle))
    }

    pub fn first_occurrence(self, frame: Frame, start: Frame, end: Frame) -> Option<Frame> {
        self.occurrence_series(frame, start, end)
            .into_iter()
            .map(|(first, _, _)| first)
            .min()
    }

    /// Timeline frame of an authored key in the forward pattern.
    pub fn key_frame_at(self, frame: Frame) -> Frame {
        self.origin + frame
    }

    pub fn key_time_at(self, frame: Frame) -> Time {
        Time::from_frame(self.key_frame_at(frame), self.frame_rate)
    }

    pub fn pattern_time_range(self) -> RangeInclusive<Time> {
        self.key_time_at(Frame::ZERO)..=self.key_time_at(self.span)
    }
}

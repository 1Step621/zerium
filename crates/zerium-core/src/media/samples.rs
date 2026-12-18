//! The relation between authored frames and the samples of an audio stream.

use crate::time::{Frame, FrameRate};

/// Converts between authored frames and the samples of an audio stream.
///
/// Authored frames are whole video frames; audio is sampled at its own rate.
/// The two meet at the sample boundary of each frame, which both the mixer
/// and the export follow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SampleClock {
    frame_rate: FrameRate,
    sample_rate: u32,
}

impl SampleClock {
    pub fn new(frame_rate: FrameRate, sample_rate: u32) -> Self {
        Self {
            frame_rate,
            sample_rate,
        }
    }

    /// The first sample of the authored frame.
    pub fn sample_boundary(self, frame: Frame) -> Frame {
        let numerator = frame
            .get()
            .unsigned_abs()
            .saturating_mul(u128::from(self.sample_rate))
            .saturating_mul(u128::from(self.frame_rate.denominator()));
        let divisor = u128::from(self.frame_rate.numerator());
        let samples = if frame < Frame::ZERO {
            numerator.div_ceil(divisor)
        } else {
            numerator / divisor
        };
        let result = Frame::new(samples.min(u64::MAX as u128) as u64);
        if frame < Frame::ZERO { -result } else { result }
    }

    /// The authored frame that contains the sample.
    pub fn frame_at_sample(self, sample: Frame) -> Option<Frame> {
        if self.sample_rate == 0 {
            return None;
        }
        let numerator = sample
            .get()
            .checked_add(1)?
            .checked_mul(i128::from(self.frame_rate.numerator()))?
            .checked_sub(1)?;
        let denominator = i128::from(self.sample_rate) * i128::from(self.frame_rate.denominator());
        Some(
            Frame::new(numerator.div_euclid(denominator))
                .clamp(-Frame::MAX_POSITION, Frame::MAX_POSITION),
        )
    }
}

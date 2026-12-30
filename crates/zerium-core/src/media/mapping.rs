use crate::{media::MediaPlaybackError, time::Time};

/// Source offset and playback speed. The timeline interval is stored on the item.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TimeMapping {
    source_offset: Time,
    speed: f32,
}

impl Default for TimeMapping {
    fn default() -> Self {
        Self {
            source_offset: Time::ZERO,
            speed: 1.,
        }
    }
}

impl TimeMapping {
    pub const MIN_SPEED: f64 = 0.;
    pub const MAX_SPEED: f64 = 1000.;

    pub fn new(source_offset: Time, speed: f32) -> Result<Self, MediaPlaybackError> {
        if !speed.is_finite() || !(Self::MIN_SPEED..=Self::MAX_SPEED).contains(&f64::from(speed)) {
            return Err(MediaPlaybackError::InvalidSpeed);
        }
        if source_offset < Time::ZERO {
            return Err(MediaPlaybackError::InvalidSourceRange);
        }
        Ok(Self {
            source_offset,
            speed,
        })
    }

    pub fn source_offset(self) -> Time {
        self.source_offset
    }

    pub fn speed(self) -> f64 {
        f64::from(self.speed)
    }

    pub fn source_time(self, local_time: Time) -> Time {
        self.source_offset + local_time * self.speed()
    }
}

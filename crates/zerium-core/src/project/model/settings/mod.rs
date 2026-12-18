//! Project output settings and guide configuration.
mod error;
pub use error::{ExportSettingsError, ProjectSettingsError};
mod export;
use std::num::NonZeroU32;

pub use export::{
    AudioCodec, ExportBitDepth, ExportColorRange, ExportColorSettings, ExportColorSpace,
    ExportContainer, ExportSettings, VideoCodec,
};
use num_rational::Ratio;
use serde::{Deserialize, Serialize};

use crate::time::{Frame, FrameRate, Time};

/// Project-wide guide spacing and origin, independent of the frame grid.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct BeatGuide {
    bpm: f32,
    offset_seconds: Time,
}

impl BeatGuide {
    pub const fn new(bpm: f32, offset_seconds: Time) -> Option<Self> {
        if bpm.is_finite() && bpm > 0. {
            Some(Self {
                bpm,
                offset_seconds,
            })
        } else {
            None
        }
    }

    pub const fn bpm(self) -> f32 {
        self.bpm
    }

    pub const fn offset(self) -> Time {
        self.offset_seconds
    }

    pub fn beat_period(self) -> Time {
        Time::new(60.).unwrap() / f64::from(self.bpm)
    }
}

impl Default for BeatGuide {
    fn default() -> Self {
        Self {
            bpm: 60.,
            offset_seconds: Time::ZERO,
        }
    }
}

impl<'de> Deserialize<'de> for BeatGuide {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Fields {
            bpm: f32,
            offset_seconds: Time,
        }

        let fields = Fields::deserialize(deserializer)?;
        Self::new(fields.bpm, fields.offset_seconds).ok_or_else(|| {
            serde::de::Error::custom(
                "BPM must be finite and greater than zero, and its offset must be finite",
            )
        })
    }
}

/// Pixel dimensions of the project's final frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ProjectResolution {
    width: NonZeroU32,
    height: NonZeroU32,
}

impl ProjectResolution {
    pub const MAX_DIMENSION: u32 = 8_192;
    pub const DEFAULT: Self = Self {
        width: NonZeroU32::new(1_920).unwrap(),
        height: NonZeroU32::new(1_080).unwrap(),
    };

    pub const fn new(width: u32, height: u32) -> Option<Self> {
        if width > Self::MAX_DIMENSION || height > Self::MAX_DIMENSION {
            return None;
        }
        match (NonZeroU32::new(width), NonZeroU32::new(height)) {
            (Some(width), Some(height)) => Some(Self { width, height }),
            _ => None,
        }
    }

    pub const fn width(self) -> u32 {
        self.width.get()
    }

    pub const fn height(self) -> u32 {
        self.height.get()
    }

    pub fn aspect_ratio(self) -> f32 {
        self.width() as f32 / self.height() as f32
    }
}

/// Preserve a frame position in seconds when applying a project frame-rate change.
pub(crate) fn retime_frame(
    frame: Frame,
    source: FrameRate,
    target: FrameRate,
) -> Result<Frame, ProjectSettingsError> {
    // The position in seconds is the frame count of the source cadence.
    let factor = Ratio::new(
        i128::from(target.numerator()) * i128::from(source.denominator()),
        i128::from(source.numerator()) * i128::from(target.denominator()),
    );
    let scaled = frame
        .get()
        .checked_mul(*factor.numer())
        .ok_or(ProjectSettingsError::FramePositionOverflow)?;
    let position = Ratio::new(scaled, *factor.denom()).round().to_integer();
    let result = u64::try_from(position.unsigned_abs())
        .map_err(|_| ProjectSettingsError::FramePositionOverflow)?;
    Ok(Frame::new(if position < 0 {
        -i128::from(result)
    } else {
        i128::from(result)
    }))
}

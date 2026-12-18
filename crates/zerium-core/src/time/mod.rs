//! Physical time, integer frame units and rational cadence, shared by media and projects.
pub mod clock;
mod error;
pub use error::{FrameRateParseError, TimeError};

use std::{
    cmp::Ordering,
    hash::{Hash, Hasher},
    ops::{Add, Div, Mul, Neg, Sub},
    str::FromStr,
    time::Duration,
};

use num_rational::Ratio;
use serde::{Deserialize, Serialize};

/// A continuous position or interval in seconds, shared by timelines and media.
/// Negative offsets are valid. Discrete clocks convert with their cadence;
/// native timestamps enter through boundary conversions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(try_from = "f64", into = "f64")]
pub struct Time(f64);

impl Eq for Time {}

impl Ord for Time {
    fn cmp(&self, other: &Self) -> Ordering {
        self.0.partial_cmp(&other.0).expect("finite seconds")
    }
}

impl PartialOrd for Time {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Hash for Time {
    fn hash<H: Hasher>(&self, state: &mut H) {
        // Numeric equality treats signed zeros as equal.
        (if self.0 == 0. { 0. } else { self.0 })
            .to_bits()
            .hash(state);
    }
}

impl Time {
    pub const ZERO: Self = Self(0.);

    pub const fn new(value: f64) -> Option<Self> {
        if value.is_finite() {
            Some(Self(value))
        } else {
            None
        }
    }

    pub fn from_frame(frame: Frame, rate: FrameRate) -> Self {
        Self(frame.get() as f64 * f64::from(rate.denominator()) / f64::from(rate.numerator()))
    }

    pub fn frames(self, rate: FrameRate) -> f64 {
        self.0 * rate.fps()
    }

    pub fn nearest_frame(self, rate: FrameRate) -> Frame {
        Frame::new(self.frames(rate).round() as i128)
    }

    pub fn interpolate(self, end: Self, progress: f64) -> Self {
        self + (end - self) * progress
    }

    /// Seconds, exposed only at numeric input/output boundaries.
    pub fn get(self) -> f64 {
        self.0
    }

    pub fn to_duration(self) -> Option<Duration> {
        Duration::try_from_secs_f64(self.0).ok()
    }

    pub fn abs(self) -> Self {
        Self(self.0.abs())
    }

    pub fn rem_euclid(self, period: Self) -> Self {
        Self::new(self.0.rem_euclid(period.0)).expect("positive finite time period")
    }
}

impl From<Duration> for Time {
    fn from(duration: Duration) -> Self {
        Self(duration.as_secs_f64())
    }
}

impl TryFrom<f64> for Time {
    type Error = TimeError;

    fn try_from(value: f64) -> Result<Self, Self::Error> {
        Self::new(value).ok_or(TimeError)
    }
}

impl From<Time> for f64 {
    fn from(value: Time) -> Self {
        value.0
    }
}

impl Add for Time {
    type Output = Self;

    fn add(self, other: Self) -> Self {
        Self::new(self.0 + other.0).expect("finite time sum")
    }
}

impl Sub for Time {
    type Output = Self;

    fn sub(self, other: Self) -> Self {
        Self::new(self.0 - other.0).expect("finite time difference")
    }
}

impl Neg for Time {
    type Output = Self;

    fn neg(self) -> Self {
        Self(-self.0)
    }
}

impl Mul<f64> for Time {
    type Output = Self;

    fn mul(self, factor: f64) -> Self {
        Self::new(self.0 * factor).expect("finite time scale")
    }
}

impl Div<f64> for Time {
    type Output = Self;

    fn div(self, divisor: f64) -> Self {
        Self::new(self.0 / divisor).expect("finite time scale")
    }
}

impl Div for Time {
    type Output = f64;

    fn div(self, other: Self) -> f64 {
        self.0 / other.0
    }
}

/// A signed discrete position, interval or displacement at a known cadence.
#[derive(
    Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq, Hash, PartialOrd, Ord,
)]
#[serde(transparent)]
pub struct Frame(pub(crate) i128);

impl Frame {
    pub const ZERO: Self = Self(0);
    pub const ONE: Self = Self(1);
    pub const MAX_POSITION: Self = Self(u64::MAX as i128);

    pub fn new(value: impl Into<i128>) -> Self {
        Self(value.into())
    }

    pub const fn get(self) -> i128 {
        self.0
    }

    pub const fn checked_add(self, other: Self) -> Option<Self> {
        match self.0.checked_add(other.0) {
            Some(value) => Some(Self(value)),
            None => None,
        }
    }

    pub const fn checked_sub(self, other: Self) -> Option<Self> {
        match self.0.checked_sub(other.0) {
            Some(value) => Some(Self(value)),
            None => None,
        }
    }

    pub const fn saturating_add(self, other: Self) -> Self {
        Self(self.0.saturating_add(other.0))
    }

    pub const fn saturating_sub(self, other: Self) -> Self {
        Self(self.0.saturating_sub(other.0))
    }

    pub const fn abs(self) -> Self {
        Self(self.0.abs())
    }

    pub const fn rem_euclid(self, period: Self) -> Self {
        Self(self.0.rem_euclid(period.0))
    }
}

impl std::fmt::Display for Frame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl Add for Frame {
    type Output = Self;

    fn add(self, other: Self) -> Self {
        self.checked_add(other).expect("frame sum is in range")
    }
}

impl Sub for Frame {
    type Output = Self;

    fn sub(self, other: Self) -> Self {
        self.checked_sub(other)
            .expect("frame difference is in range")
    }
}

impl Neg for Frame {
    type Output = Self;

    fn neg(self) -> Self {
        Self(
            self.0
                .checked_neg()
                .expect("frame displacement is in range"),
        )
    }
}

impl Mul<i128> for Frame {
    type Output = Self;

    fn mul(self, factor: i128) -> Self {
        Self(
            self.0
                .checked_mul(factor)
                .expect("frame product is in range"),
        )
    }
}

impl Div<i128> for Frame {
    type Output = Self;

    fn div(self, divisor: i128) -> Self {
        Self(self.0 / divisor)
    }
}

/// Positive rational frame rate, shared by timelines, sources and outputs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FrameRate {
    rate: Ratio<u32>,
}

impl FrameRate {
    /// Thirty frames per second, already in lowest terms.
    pub const FPS_30: Self = Self {
        rate: Ratio::new_raw(30, 1),
    };

    /// The rate in lowest terms, so equal cadences compare and hash alike.
    pub fn new(numerator: u32, denominator: u32) -> Option<Self> {
        if numerator == 0 || denominator == 0 {
            return None;
        }
        Some(Self {
            rate: Ratio::new(numerator, denominator),
        })
    }

    /// Recover a simple rational from an authored f32, including 30000/1001.
    /// Using a rounded decimal cadence would shift exact timeline boundaries.
    pub(crate) fn from_fps(fps: f32) -> Option<Self> {
        if !fps.is_finite() || fps <= 0. {
            return None;
        }
        let mut remainder = f64::from(fps);
        let (mut n0, mut n1) = (0_u64, 1_u64);
        let (mut d0, mut d1) = (1_u64, 0_u64);
        loop {
            let whole = remainder.floor() as u64;
            let n = whole.checked_mul(n1)?.checked_add(n0)?;
            let d = whole.checked_mul(d1)?.checked_add(d0)?;
            let rate = Self::new(u32::try_from(n).ok()?, u32::try_from(d).ok()?);
            if let Some(rate) = rate
                && rate.fps() as f32 == fps
            {
                return Some(rate);
            }
            let fraction = remainder - whole as f64;
            if fraction == 0. {
                return None;
            }
            remainder = 1. / fraction;
            (n0, n1) = (n1, n);
            (d0, d1) = (d1, d);
        }
    }

    /// Round an occupied interval up to whole frames, with at least one frame.
    pub fn duration_in_frames(self, duration: Time) -> Frame {
        let frames = (duration.frames(self) - 1e-7).ceil();
        Frame::new(frames.clamp(1., u64::MAX as f64) as i128)
    }

    /// The rate multiplied by an integer factor, in lowest terms.
    pub fn scaled_by(self, factor: u32) -> Option<Self> {
        let scaled = Ratio::new(
            u64::from(self.numerator()).checked_mul(u64::from(factor))?,
            u64::from(self.denominator()),
        );
        Some(Self {
            rate: Ratio::new(
                u32::try_from(*scaled.numer()).ok()?,
                u32::try_from(*scaled.denom()).ok()?,
            ),
        })
    }

    /// Frames per second, as a float for display and sampling.
    pub fn fps(self) -> f64 {
        f64::from(self.numerator()) / f64::from(self.denominator())
    }

    pub const fn numerator(self) -> u32 {
        *self.rate.numer()
    }

    pub const fn denominator(self) -> u32 {
        *self.rate.denom()
    }
}

impl FromStr for FrameRate {
    type Err = FrameRateParseError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let value = value.trim();
        let invalid = || FrameRateParseError::InvalidFormat;
        let (numerator, denominator) = match value.split_once('/') {
            Some((numerator, denominator)) => (
                numerator.trim().parse::<u32>().map_err(|_| invalid())?,
                denominator.trim().parse::<u32>().map_err(|_| invalid())?,
            ),
            None => decimal_ratio(value).ok_or_else(invalid)?,
        };
        FrameRate::new(numerator, denominator).ok_or(FrameRateParseError::NonPositive)
    }
}

fn decimal_ratio(value: &str) -> Option<(u32, u32)> {
    let Some((integer, fraction)) = value.split_once('.') else {
        return Some((value.parse().ok()?, 1));
    };
    let denominator = 10_u32.checked_pow(fraction.len() as u32)?;
    let numerator = format!("{integer}{fraction}").parse::<u32>().ok()?;
    Some((numerator, denominator))
}

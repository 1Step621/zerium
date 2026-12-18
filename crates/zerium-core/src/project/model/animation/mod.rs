//! Animation interpolation, scalar tracks, and evaluation.

mod interpolation;
mod timing;
mod track;

pub use timing::{AnimationClock, AnimationRepeat, RepeatMode};
pub use track::{AnimationTiming, ScalarTrack, StopValueSource};

pub use self::interpolation::{
    BezierHandle, EasingDirection, EasingFamily, SegmentInterpolation, interpolate_scalar,
};

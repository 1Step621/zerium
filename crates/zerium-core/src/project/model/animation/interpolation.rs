//! Segment interpolation modes and their mathematical evaluation.

use std::num::NonZeroU32;

use serde::{Deserialize, Serialize};

use crate::property::ScalarValue;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BezierHandle {
    In,
    Out,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EasingFamily {
    Bezier,
    Sine,
    Quad,
    Bounce,
    Elastic,
}

impl std::fmt::Display for EasingFamily {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Bezier => "Bezier",
            Self::Sine => "Sine",
            Self::Quad => "Quad",
            Self::Bounce => "Bounce",
            Self::Elastic => "Elastic",
        })
    }
}

impl EasingFamily {
    fn ease_in(self, progress: f32) -> f32 {
        match self {
            Self::Bezier => cubic_bezier_progress(progress, 0.42, 0., 1., 1.),
            Self::Sine => 1. - (progress * std::f32::consts::FRAC_PI_2).cos(),
            Self::Quad => progress * progress,
            Self::Bounce => 1. - bounce_out(1. - progress),
            Self::Elastic if progress == 0. || progress == 1. => progress,
            Self::Elastic => {
                const PERIOD: f32 = std::f32::consts::TAU / 3.;
                -2_f32.powf(10. * progress - 10.) * ((10. * progress - 10.75) * PERIOD).sin()
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EasingDirection {
    In,
    Out,
    InOut,
}

impl std::fmt::Display for EasingDirection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::In => "In",
            Self::Out => "Out",
            Self::InOut => "In / Out",
        })
    }
}

impl EasingDirection {
    fn apply(self, family: EasingFamily, progress: f32) -> f32 {
        match self {
            Self::In => family.ease_in(progress),
            Self::Out => 1. - family.ease_in(1. - progress),
            Self::InOut if progress < 0.5 => family.ease_in(progress * 2.) / 2.,
            Self::InOut => 1. - family.ease_in((1. - progress) * 2.) / 2.,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CubicBezier {
    handle_out: [f32; 2],
    handle_in: [f32; 2],
}

impl Default for CubicBezier {
    fn default() -> Self {
        Self {
            handle_out: [1. / 3., 1. / 3.],
            handle_in: [2. / 3., 2. / 3.],
        }
    }
}

impl CubicBezier {
    pub fn handle(&self, handle: BezierHandle) -> [f32; 2] {
        match handle {
            BezierHandle::In => self.handle_in,
            BezierHandle::Out => self.handle_out,
        }
    }

    pub fn set_handle(&mut self, handle: BezierHandle, position: [f32; 2]) -> bool {
        if !position.iter().all(|value| value.is_finite()) {
            return false;
        }
        let position = [position[0].clamp(0., 1.), position[1]];
        let target = match handle {
            BezierHandle::In => &mut self.handle_in,
            BezierHandle::Out => &mut self.handle_out,
        };
        if *target == position {
            return false;
        }
        *target = position;
        true
    }

    fn is_valid(self) -> bool {
        [self.handle_out, self.handle_in].into_iter().all(|handle| {
            handle.iter().all(|value| value.is_finite()) && (0. ..=1.).contains(&handle[0])
        })
    }

    fn evaluate(self, progress: f32) -> f32 {
        cubic_bezier_progress(
            progress,
            self.handle_out[0],
            self.handle_out[1],
            self.handle_in[0],
            self.handle_in[1],
        )
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SegmentInterpolation {
    #[default]
    Linear,
    Hold,
    Steps {
        count: NonZeroU32,
    },
    Ease {
        family: EasingFamily,
        direction: EasingDirection,
    },
    Custom(CubicBezier),
}

impl SegmentInterpolation {
    pub fn evaluate(self, progress: f32) -> f32 {
        let progress = progress.clamp(0., 1.);
        if progress == 0. || progress == 1. {
            return progress;
        }
        match self {
            Self::Linear => progress,
            Self::Hold => 0.,
            Self::Steps { count } => {
                let count = count.get() as f32;
                (progress * count).floor() / count
            }
            Self::Ease { family, direction } => direction.apply(family, progress),
            Self::Custom(curve) => curve.evaluate(progress),
        }
    }

    /// Equal held intervals, with jumps at their ends. Hold is a single interval.
    pub fn step_count(self) -> Option<NonZeroU32> {
        match self {
            Self::Hold => Some(NonZeroU32::MIN),
            Self::Steps { count } => Some(count),
            _ => None,
        }
    }

    pub fn is_valid(self) -> bool {
        match self {
            Self::Custom(curve) => curve.is_valid(),
            _ => true,
        }
    }
}

fn cubic_bezier_progress(progress: f32, x1: f32, y1: f32, x2: f32, y2: f32) -> f32 {
    let mut low = 0.;
    let mut high = 1.;
    for _ in 0..24 {
        let t = (low + high) * 0.5;
        if cubic(x1, x2, t) < progress {
            low = t;
        } else {
            high = t;
        }
    }
    cubic(y1, y2, (low + high) * 0.5)
}

fn bounce_out(progress: f32) -> f32 {
    const N1: f32 = 7.5625;
    const D1: f32 = 2.75;

    if progress < 1. / D1 {
        N1 * progress * progress
    } else if progress < 2. / D1 {
        let progress = progress - 1.5 / D1;
        N1 * progress * progress + 0.75
    } else if progress < 2.5 / D1 {
        let progress = progress - 2.25 / D1;
        N1 * progress * progress + 0.9375
    } else {
        let progress = progress - 2.625 / D1;
        N1 * progress * progress + 0.984_375
    }
}

// Segment endpoints are always (0, 0) and (1, 1).
fn cubic(point_a: f32, point_b: f32, t: f32) -> f32 {
    let inverse = 1. - t;
    3. * inverse.powi(2) * t * point_a + 3. * inverse * t.powi(2) * point_b + t.powi(3)
}

fn lerp<T: num_traits::Float>(from: T, to: T, progress: T) -> T {
    if progress == T::zero() {
        return from;
    }
    if progress == T::one() {
        return to;
    }
    // Avoid overflow in the difference when the endpoints have opposite signs.
    if from.is_sign_positive() != to.is_sign_positive() {
        from * (T::one() - progress) + to * progress
    } else {
        from + (to - from) * progress
    }
}

pub fn interpolate_scalar(
    from_value: &ScalarValue,
    to_value: &ScalarValue,
    progress: f32,
) -> Option<ScalarValue> {
    if !progress.is_finite() {
        return None;
    }
    match (from_value, to_value) {
        (ScalarValue::F64(from), ScalarValue::F64(to)) => {
            Some(ScalarValue::F64(lerp(*from, *to, f64::from(progress))))
        }
        (ScalarValue::F32(from), ScalarValue::F32(to)) => {
            Some(ScalarValue::F32(lerp(*from, *to, progress)))
        }
        (ScalarValue::I32(from), ScalarValue::I32(to)) => {
            let progress = f64::from(progress);
            let value = f64::from(*from) + (f64::from(*to) - f64::from(*from)) * progress;
            Some(ScalarValue::I32(
                value
                    .round()
                    .clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32,
            ))
        }
        (ScalarValue::U32(from), ScalarValue::U32(to)) => {
            let progress = f64::from(progress);
            let value = f64::from(*from) + (f64::from(*to) - f64::from(*from)) * progress;
            Some(ScalarValue::U32(
                value.round().clamp(0.0, f64::from(u32::MAX)) as u32,
            ))
        }
        (ScalarValue::Path(from), ScalarValue::Path(to)) => Some(ScalarValue::Path(
            crate::property::path::interpolate(from, to, progress).unwrap_or_else(|| from.clone()),
        )),
        (ScalarValue::Color(from), ScalarValue::Color(to)) => {
            Some(ScalarValue::Color(std::array::from_fn(|index| {
                lerp(from[index], to[index], progress)
            })))
        }
        _ => None,
    }
}

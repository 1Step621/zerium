//! Convert the old cardinal spline into the equivalent cubic SVG segments.
use std::collections::BTreeSet;

use kurbo::{BezPath, Point};

use super::{ProjectError, Scalar, ScalarValue, StoredOwner, legacy};
use crate::{
    project::{
        animation::{
            AnimationClock, AnimationRepeat, RepeatMode, ScalarTrack, SegmentInterpolation,
        },
        persistence::migration::element_defaults,
    },
    property::PropertySchema,
    time::{Frame, FrameRate, Time},
};

fn invalid() -> ProjectError {
    ProjectError::InvalidData("Invalid legacy spline geometry or animation".into())
}

fn take(
    owner: &mut StoredOwner,
    schema: &PropertySchema,
    duration: Frame,
) -> Result<Vec<Scalar>, ProjectError> {
    let elements = owner.remove(schema.id()).unwrap_or_else(|| {
        (0..schema.initial_array().map_or(1, <[_]>::len))
            .map(|index| {
                element_defaults(schema, index)
                    .into_iter()
                    .map(Scalar::Constant)
                    .collect()
            })
            .collect()
    });
    schema
        .validate_elements(&elements, |contract, scalar| {
            scalar.is_valid_for(contract, duration)
        })
        .map_err(|_| invalid())?;
    Ok(elements.into_iter().flatten().collect())
}

pub(super) fn convert(owner: &mut StoredOwner, duration: Frame) -> Result<Scalar, ProjectError> {
    let [points, tension, closed] = &*legacy::SHAPE;
    let points = take(owner, points, duration)?;
    let tension = take(owner, tension, duration)?.remove(0);
    let closed = take(owner, closed, duration)?[0]
        .initial_value()
        .as_bool()
        .ok_or_else(invalid)?;
    let closed = closed && points.len() >= 6;
    // The old item only filled closed splines with at least three vertices.
    if !closed && owner.contains_key("fill_enabled") {
        owner.insert(
            "fill_enabled".into(),
            vec![vec![Scalar::Constant(ScalarValue::Bool(false))]],
        );
    }
    let tracks: Vec<_> = points
        .iter()
        .chain([&tension])
        .filter_map(Scalar::track)
        .collect();
    let Some(first) = tracks.first() else {
        return Ok(Scalar::Constant(shape(
            &points, &tension, closed, None, false,
        )?));
    };

    // Keep common clocks and easing. A fixed tension makes the conversion
    // affine in the anchors, and fixed anchors make it affine in tension.
    let repeat = first.repeat();
    let common_clock = tracks.iter().all(|t| {
        t.repeat() == repeat
            || (t.repeat().mode() == RepeatMode::None && repeat.mode() == RepeatMode::None)
    });
    let common_timing = common_clock
        && tracks.iter().all(|t| {
            t.stops().len() == first.stops().len()
                && t.stops()
                    .iter()
                    .zip(first.stops())
                    .enumerate()
                    .all(|(i, (a, b))| {
                        a.frame() == b.frame()
                            && t.segment_interpolation(i) == first.segment_interpolation(i)
                    })
        });
    let linear = tracks.iter().all(|t| {
        (0..t.stops().len() - 1)
            .all(|i| t.segment_interpolation(i) == Some(SegmentInterpolation::Linear))
    });
    let affine = tension.track().is_none() || tracks.len() == 1;
    let repeat = if common_clock {
        repeat
    } else {
        AnimationRepeat::new(RepeatMode::None, duration, Frame::ZERO)
    };
    let span = repeat.pattern_span(duration);
    let mut frames = BTreeSet::new();
    if common_clock {
        frames.extend(
            tracks
                .iter()
                .flat_map(|t| t.stops().iter().map(|key| key.frame())),
        );
    }
    let bake = !common_clock || !affine || !(linear || common_timing);
    if bake {
        // Independent easing, products and different repeat periods cannot
        // be represented by one easing curve. Bound expansion for long clips.
        const MAX_VERTICES: i128 = 500_000;
        let limit = MAX_VERTICES / (points.len() as i128 / 2);
        let step = ((span.get() + limit - 1) / limit).max(1);
        frames.extend((0..span.get()).step_by(step as usize).map(Frame::new));
        frames.insert(span);
    }
    let mut keys = Vec::with_capacity(frames.len());
    for (index, frame) in frames.into_iter().enumerate() {
        let value = shape(&points, &tension, closed, Some(frame), !common_clock)?;
        let interpolation = if bake || !common_timing {
            SegmentInterpolation::Linear
        } else {
            first.segment_interpolation(index).unwrap_or_default()
        };
        keys.push((frame, value, interpolation));
    }
    Ok(Scalar::Animated(ScalarTrack::from_keys(repeat, keys)))
}

fn shape(
    points: &[Scalar],
    tension: &Scalar,
    closed: bool,
    frame: Option<Frame>,
    apply_repeat: bool,
) -> Result<ScalarValue, ProjectError> {
    let sample = |s: &Scalar| -> Result<f64, ProjectError> {
        let value = match (s, frame) {
            (Scalar::Animated(track), Some(frame)) => {
                // Both conversion directions use the same rate, so integer
                // frame sampling is independent of document FPS.
                let rate = FrameRate::FPS_30;
                let local = if apply_repeat {
                    AnimationClock::new(Frame::ZERO, track, rate).local_frame_at(frame)
                } else {
                    frame
                };
                track
                    .evaluate(Time::from_frame(local, rate), rate)
                    .and_then(|v| v.as_f32())
            }
            // Separate numeric bindings cannot be represented by a single
            // path binding. Their persisted fallback is the authored value.
            _ => s.initial_value().as_f32(),
        };
        value.map(f64::from).ok_or_else(invalid)
    };
    let points = points
        .as_chunks::<2>()
        .0
        .iter()
        .map(|p| {
            Ok(Point::new(
                sample(&p[0])?.clamp(0., 100.),
                sample(&p[1])?.clamp(0., 100.),
            ))
        })
        .collect::<Result<Vec<_>, ProjectError>>()?;
    let scale = (1. - sample(tension)?.clamp(-100., 100.) / 100.) / 6.;
    let n = points.len();
    let mut curve = BezPath::new();
    curve.move_to(points[0]);
    for i in 0..if closed { n } else { n - 1 } {
        let prev = if closed {
            (i + n - 1) % n
        } else {
            i.saturating_sub(1)
        };
        let next = if closed {
            (i + 2) % n
        } else {
            (i + 2).min(n - 1)
        };
        let a = points[i];
        let b = points[(i + 1) % n];
        curve.curve_to(
            a + (b - points[prev]) * scale,
            b - (points[next] - a) * scale,
            b,
        );
    }
    if closed {
        curve.close_path();
    }
    Ok(ScalarValue::Path(curve.to_svg()))
}

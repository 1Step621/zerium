//! Typed scalar tracks with integer authored frames and continuous evaluation.
use std::{
    collections::BTreeSet,
    ops::{Range, RangeInclusive},
};

use serde::{Deserialize, Serialize};

use crate::{
    project::animation::{
        AnimationRepeat, SegmentInterpolation, interpolate_scalar, timing::scale_frames,
    },
    property::{ScalarSchema, ScalarValue},
    time::{Frame, FrameRate, Time},
};

const COLOR_VALUE_EPSILON: f32 = 0.000_01;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct AnimationStop {
    frame: Frame,
    value: ScalarValue,
    // Interpolation to the next key; unused on the final key.
    interpolation: SegmentInterpolation,
}

impl AnimationStop {
    pub const fn frame(&self) -> Frame {
        self.frame
    }

    pub const fn value(&self) -> &ScalarValue {
        &self.value
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ScalarTrack {
    repeat: AnimationRepeat,
    stops: Vec<AnimationStop>,
}

/// Existing key whose value is copied when inserting a new stop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopValueSource {
    Previous,
    Next,
}

/// Value-independent key timing, interpolation curves, and repeat settings.
#[derive(Clone, Debug)]
pub struct AnimationTiming {
    repeat: AnimationRepeat,
    keys: Vec<KeyTiming>,
}

#[derive(Clone, Copy, Debug)]
struct KeyTiming {
    frame: Frame,
    interpolation: SegmentInterpolation,
}

impl ScalarTrack {
    /// Construct a migrated track. The property loader validates it against
    /// the destination schema and the item's duration.
    pub(in crate::project) fn from_keys(
        repeat: AnimationRepeat,
        keys: impl IntoIterator<Item = (Frame, ScalarValue, SegmentInterpolation)>,
    ) -> Self {
        Self {
            repeat,
            stops: keys
                .into_iter()
                .map(|(frame, value, interpolation)| AnimationStop {
                    frame,
                    value,
                    interpolation,
                })
                .collect(),
        }
    }

    pub(crate) fn from_value(
        value: ScalarValue,
        schema: &ScalarSchema,
        duration: Frame,
    ) -> Option<Self> {
        if !schema.animatable() || !schema.accepts(&value) {
            return None;
        }
        Some(Self {
            repeat: AnimationRepeat::new(
                crate::project::animation::RepeatMode::None,
                duration,
                Frame::ZERO,
            ),
            stops: vec![
                AnimationStop {
                    frame: Frame::ZERO,
                    value: value.clone(),
                    interpolation: SegmentInterpolation::default(),
                },
                AnimationStop {
                    frame: (duration - Frame::ONE).max(Frame::ONE),
                    value,
                    interpolation: SegmentInterpolation::default(),
                },
            ],
        })
    }

    pub fn timing(&self) -> AnimationTiming {
        AnimationTiming {
            repeat: self.repeat,
            keys: self
                .stops
                .iter()
                .map(|key| KeyTiming {
                    frame: key.frame,
                    interpolation: key.interpolation,
                })
                .collect(),
        }
    }

    pub(crate) fn from_timing(
        timing: &AnimationTiming,
        value: ScalarValue,
        schema: &ScalarSchema,
        duration: Frame,
    ) -> Option<Self> {
        if !schema.animatable() || !schema.accepts(&value) {
            return None;
        }
        let mut track = Self {
            repeat: timing.repeat,
            stops: timing
                .keys
                .iter()
                .map(|key| AnimationStop {
                    frame: key.frame,
                    value: value.clone(),
                    interpolation: key.interpolation,
                })
                .collect(),
        };
        track.set_repeat(timing.repeat, duration);
        Some(track)
    }

    pub fn span(&self) -> Frame {
        self.stops
            .last()
            .map_or(Frame::ONE, |stop| stop.frame)
            .max(Frame::ONE)
    }

    pub fn repeat(&self) -> AnimationRepeat {
        self.repeat
    }

    pub(crate) fn set_repeat(&mut self, repeat: AnimationRepeat, duration: Frame) {
        self.resize_span(repeat.pattern_span(duration));
        self.repeat = repeat;
    }

    /// Rescale keys with their outgoing curves. Interior keys take priority
    /// over endpoints; collisions between interior keys keep the later key.
    fn resize_span(&mut self, span: Frame) {
        let previous_span = self.span();
        if previous_span == span {
            return;
        }
        let last = self.stops.len() - 1;
        let mut keys: Vec<AnimationStop> = Vec::with_capacity(self.stops.len());
        for (index, mut stop) in self.stops.drain(..).enumerate() {
            stop.frame = scale_frames(stop.frame, span, previous_span);
            if let Some(previous) = keys.last_mut()
                && previous.frame == stop.frame
            {
                if index != last {
                    *previous = stop;
                }
            } else {
                keys.push(stop);
            }
        }
        keys.last_mut().expect("track endpoint").interpolation = SegmentInterpolation::default();
        self.stops = keys;
    }

    fn values_are_equal(left: &ScalarValue, right: &ScalarValue) -> bool {
        match (left, right) {
            (ScalarValue::Color(left), ScalarValue::Color(right)) => left
                .iter()
                .zip(right)
                .all(|(left, right)| (left - right).abs() <= COLOR_VALUE_EPSILON),
            _ => left == right,
        }
    }

    pub fn stops(&self) -> &[AnimationStop] {
        &self.stops
    }

    pub fn segment_interpolation(&self, segment: usize) -> Option<SegmentInterpolation> {
        self.stops.get(segment.checked_add(1)?)?;
        Some(self.stops[segment].interpolation)
    }

    pub fn stop_index_at(&self, frame: Frame) -> Option<usize> {
        self.stops
            .binary_search_by_key(&frame, AnimationStop::frame)
            .ok()
    }

    /// Exact authored keys are compared in frames, without a normalized epsilon.
    pub fn stop_indices_for_segment(&self, frame: Frame) -> Range<usize> {
        if self.stops.len() < 2 {
            return 0..0;
        }
        let right = self.stops.partition_point(|stop| stop.frame < frame);
        if self
            .stops
            .get(right)
            .is_some_and(|stop| stop.frame == frame)
        {
            return right..right + 1;
        }
        match right {
            0 => 0..1,
            right if right >= self.stops.len() => right - 1..right,
            right => right - 1..right + 1,
        }
    }

    /// Playback and temporal effects can sample between the integer keys.
    pub fn evaluate(&self, time: Time, rate: FrameRate) -> Option<ScalarValue> {
        self.evaluate_with_frames(time, rate, |frame| frame)
    }

    /// Sample the placement's stretched segment while keeping the authored keys shared.
    pub(crate) fn evaluate_extended(
        &self,
        time: Time,
        rate: FrameRate,
        at: Frame,
        span: Frame,
    ) -> Option<ScalarValue> {
        if span <= self.span() {
            return self.evaluate(time, rate);
        }
        let extra = span - self.span();
        let segment = self
            .stops
            .partition_point(|stop| stop.frame <= at)
            .clamp(1, self.stops.len() - 1)
            - 1;
        let last_unshifted = self.stops[segment].frame;
        self.evaluate_with_frames(time, rate, |frame| {
            if frame > last_unshifted {
                frame + extra
            } else {
                frame
            }
        })
    }

    fn evaluate_with_frames(
        &self,
        time: Time,
        rate: FrameRate,
        placement_frame: impl Fn(Frame) -> Frame,
    ) -> Option<ScalarValue> {
        let time = time.clamp(
            Time::ZERO,
            Time::from_frame(placement_frame(self.span()), rate),
        );
        let right = self
            .stops
            .partition_point(|stop| Time::from_frame(placement_frame(stop.frame), rate) < time)
            .min(self.stops.len().saturating_sub(1));
        let to = self.stops.get(right)?;
        let to_frame = placement_frame(to.frame);
        if Time::from_frame(to_frame, rate) == time || right == 0 {
            return Some(to.value.clone());
        }
        let from = self.stops.get(right - 1)?;
        let from_frame = placement_frame(from.frame);
        let span = to_frame - from_frame;
        if span <= Frame::ZERO {
            return None;
        }
        let local =
            ((time - Time::from_frame(from_frame, rate)) / Time::from_frame(span, rate)) as f32;
        interpolate_scalar(&from.value, &to.value, from.interpolation.evaluate(local))
    }

    /// Resolve the fixed targets of a value edit before any values change.
    pub(crate) fn value_edit_targets(
        &self,
        index: usize,
        segment: Option<usize>,
    ) -> Option<RangeInclusive<usize>> {
        let current = self.stops.get(index)?.value();
        let (first, last) = match segment {
            Some(segment) if index == segment && segment + 1 < self.stops.len() => {
                let first = self.stops[..index]
                    .iter()
                    .rposition(|stop| !Self::values_are_equal(&stop.value, current))
                    .map_or(0, |previous| previous + 1);
                (first, index)
            }
            Some(segment) if segment.checked_add(1) == Some(index) => {
                let last = self.stops[index + 1..]
                    .iter()
                    .position(|stop| !Self::values_are_equal(&stop.value, current))
                    .map_or(self.stops.len() - 1, |next| index + next);
                (index, last)
            }
            Some(_) => return None,
            None => (index, index),
        };
        Some(first..=last)
    }

    /// Apply a linked edit only after checking the whole range.
    pub(in crate::project::model) fn set_values(
        &mut self,
        schema: &ScalarSchema,
        targets: RangeInclusive<usize>,
        value: &ScalarValue,
    ) -> Option<()> {
        if targets.is_empty() || !schema.accepts(value) {
            return None;
        }
        for stop in self.stops.get_mut(targets)? {
            if !Self::values_are_equal(&stop.value, value) {
                stop.value = value.clone();
            }
        }
        Some(())
    }

    /// A new key inherits a value already validated for this track.
    pub(crate) fn insert_stop(&mut self, frame: Frame, source: StopValueSource) -> Option<usize> {
        if frame <= Frame::ZERO || frame >= self.span() {
            return None;
        }
        let insertion = self
            .stops
            .binary_search_by_key(&frame, AnimationStop::frame)
            .err()?;
        let previous = self.stops.get(insertion.checked_sub(1)?)?;
        let interpolation = previous.interpolation;
        let value = match source {
            StopValueSource::Previous => previous,
            StopValueSource::Next => self.stops.get(insertion)?,
        }
        .value
        .clone();
        self.stops.insert(
            insertion,
            AnimationStop {
                frame,
                value,
                interpolation,
            },
        );
        Some(insertion)
    }

    pub(crate) fn remove_stop(&mut self, index: usize) -> bool {
        if index == 0 || index >= self.stops.len().saturating_sub(1) {
            return false;
        }
        self.stops.remove(index);
        true
    }

    /// Selected neighbors move together. Only the unselected keys at the ends
    /// of each run constrain its offset.
    pub(crate) fn stop_offset_range(
        &self,
        indices: &BTreeSet<usize>,
    ) -> Option<RangeInclusive<Frame>> {
        if *indices.first()? == 0 || *indices.last()? >= self.stops.len().saturating_sub(1) {
            return None;
        }
        let mut min = -self.span();
        let mut max = self.span();
        for &index in indices {
            let frame = self.stops[index].frame;
            if !indices.contains(&(index - 1)) {
                min = min.max(self.stops[index - 1].frame - frame + Frame::ONE);
            }
            if !indices.contains(&(index + 1)) {
                max = max.min(self.stops[index + 1].frame - frame - Frame::ONE);
            }
        }
        (min <= max).then_some(min..=max)
    }

    pub(crate) fn move_stops(&mut self, indices: &BTreeSet<usize>, offset: Frame) -> bool {
        if offset == Frame::ZERO
            || !self
                .stop_offset_range(indices)
                .is_some_and(|range| range.contains(&offset))
        {
            return false;
        }
        for &index in indices {
            self.stops[index].frame = self.stops[index].frame + offset;
        }
        true
    }

    pub(crate) fn is_valid_for(&self, contract: &ScalarSchema, duration: Frame) -> bool {
        contract.ty().supports_animation()
            && self.stops.len() >= 2
            && self.span() == self.repeat().pattern_span(duration)
            && self.stops.first().map(AnimationStop::frame) == Some(Frame::ZERO)
            && self.stops.iter().enumerate().all(|(index, stop)| {
                (index == 0 || self.stops[index - 1].frame < stop.frame)
                    && contract.accepts(&stop.value)
                    && stop.interpolation.is_valid()
            })
    }

    pub(crate) fn set_segment_interpolation(
        &mut self,
        segment: usize,
        interpolation: SegmentInterpolation,
    ) {
        if segment < self.stops.len().saturating_sub(1) && interpolation.is_valid() {
            self.stops[segment].interpolation = interpolation;
        }
    }

    pub(crate) fn trim(&mut self, start: Frame, new_span: Frame) {
        let end = start + new_span;
        let first = self
            .stops
            .partition_point(|stop| stop.frame <= start)
            .saturating_sub(1);
        let last = self
            .stops
            .partition_point(|stop| stop.frame < end)
            .min(self.stops.len() - 1);
        let mut keys: Vec<_> = self
            .stops
            .iter()
            .enumerate()
            .filter_map(|(index, stop)| {
                // Move constant endpoints; preserve transitions by adding a key instead.
                let frame = match index {
                    0 if Self::values_are_equal(&stop.value, &self.stops[1].value) => {
                        stop.frame.min(start)
                    }
                    index
                        if index == self.stops.len() - 1
                            && Self::values_are_equal(
                                &stop.value,
                                &self.stops[index - 1].value,
                            ) =>
                    {
                        stop.frame.max(end)
                    }
                    _ => stop.frame,
                };
                (frame >= start && frame <= end).then(|| AnimationStop {
                    frame,
                    value: stop.value.clone(),
                    interpolation: stop.interpolation,
                })
            })
            .collect();
        if keys.first().is_none_or(|key| key.frame != start) {
            keys.insert(
                0,
                AnimationStop {
                    frame: start,
                    value: self.stops[first].value.clone(),
                    interpolation: SegmentInterpolation::default(),
                },
            );
        }
        if keys.last().is_none_or(|key| key.frame != end) {
            keys.push(AnimationStop {
                frame: end,
                value: self.stops[last].value.clone(),
                interpolation: SegmentInterpolation::default(),
            });
        }
        for key in &mut keys {
            // Every retained source key is an interval boundary, so its left
            // endpoint identifies the original outgoing curve directly.
            let segment = self
                .stops
                .partition_point(|stop| stop.frame <= key.frame)
                .saturating_sub(1)
                .min(self.stops.len() - 2);
            key.interpolation = self.stops[segment].interpolation;
            key.frame = key.frame - start;
        }
        keys.last_mut()
            .expect("trimmed track endpoint")
            .interpolation = SegmentInterpolation::default();
        self.stops = keys;
    }
}

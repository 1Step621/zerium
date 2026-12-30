//! Mapping of an instance timeline onto the items of its scene definition.

use crate::{
    project::{TimelineItem, animation::ScalarTrack},
    property::ScalarValue,
    time::{Frame, FrameRate, Time},
};

/// The stretch anchor of a scene instance and the extra time it adds.
pub(crate) struct SceneStretchPlan {
    point: Frame,
    extra: Frame,
}

impl SceneStretchPlan {
    pub(crate) fn new(source_duration: Frame, instance_duration: Frame, point: Frame) -> Self {
        Self {
            point: point.clamp(Frame::ZERO, source_duration - Frame::ONE),
            extra: (instance_duration - source_duration).max(Frame::ZERO),
        }
    }

    /// Inverse lookup for occupied source intervals only. This is deliberately
    /// not the clock used to sample animation or media inside a stretched item.
    pub(crate) fn source_time(&self, time: Time, rate: FrameRate) -> Time {
        let point = Time::from_frame(self.point, rate);
        if time > point {
            (time - Time::from_frame(self.extra, rate)).max(point)
        } else {
            time
        }
    }

    pub(crate) fn apply(&self, item: &mut TimelineItem) -> Option<AnimationExtension> {
        if self.extra == Frame::ZERO {
            return None;
        }
        if item.contains(self.point) {
            item.extend_duration(self.extra);
            return Some(AnimationExtension {
                extra: self.extra,
                at: (self.point - item.start()).max(Frame::ZERO),
                span: (item.duration() - Frame::ONE).max(Frame::ONE),
            });
        }
        if item.start() > self.point {
            item.move_to(item.start().saturating_add(self.extra));
        }
        None
    }
}

/// A placement can extend a non-repeating track at the scene's stretch point.
#[derive(Clone, Copy, Debug)]
pub(crate) struct AnimationExtension {
    pub(crate) extra: Frame,
    at: Frame,
    span: Frame,
}

impl AnimationExtension {
    pub(crate) fn evaluate(
        self,
        track: &ScalarTrack,
        time: Time,
        rate: FrameRate,
    ) -> Option<ScalarValue> {
        track.evaluate_extended(time, rate, self.at, self.span)
    }
}

//! Keep the unrounded source span across speed edits, stretches and FPS changes.
use super::TimelineItem;
use crate::{
    media::{MediaPlaybackError, TimeMapping},
    project::{ProjectSettingsError, ResizeMode, TimelineEditError, model::retime_frame},
    property::{PropertyCoord, ScalarValue},
    time::{Frame, FrameRate, Time},
};

// The speed property is f32. Use the same conversion for stretching and
// recognizing frame-aligned spans after a round trip through that property.
fn stretch_speed(span: Time, frames: Frame, rate: FrameRate) -> f32 {
    (span / Time::from_frame(frames, rate)) as f32
}

impl TimelineItem {
    pub(crate) fn source_duration(&self) -> Option<Time> {
        self.schema()?
            .playback()?
            .span(|id| self.authored_initial_value(id))
            .ok()
    }

    pub(super) fn set_source_duration(&mut self, span: Time) -> Result<(), TimelineEditError> {
        let schema = self.schema_arc().expect("playback item").clone();
        let playback = schema.playback().expect("playback item");
        let property = schema
            .property(&playback.source_duration)
            .expect("validated playback property");
        self.properties.set_constant(
            property,
            PropertyCoord::SINGLE,
            ScalarValue::F64(span.get()),
        )?;
        Ok(())
    }

    pub(super) fn validate_source_duration(
        &self,
        rate: FrameRate,
    ) -> Result<(), TimelineEditError> {
        let Some(span) = self.source_duration() else {
            return Ok(());
        };
        // For very long stretches multiple adjacent durations can encode the
        // same f32 speed. Preserve the exact frame count chosen by the user.
        if self
            .playing_duration(rate)
            .is_some_and(|frames| frames != self.duration)
            && !self.source_mapping().is_some_and(|mapping| {
                stretch_speed(span, self.duration, rate) == mapping.speed() as f32
            })
        {
            return Err(MediaPlaybackError::InvalidSourceRange.into());
        }
        Ok(())
    }

    fn playing_duration(&self, rate: FrameRate) -> Option<Frame> {
        let span = self.source_duration()?;
        let speed = self.source_mapping()?.speed();
        if speed == 0. {
            return None;
        }
        let duration = span / speed;
        let nearest = duration.nearest_frame(rate);
        // Stretch writes f32 speeds. Recognize a whole-frame result if converting
        // it back would produce exactly the same authored speed.
        if nearest > Frame::ZERO && stretch_speed(span, nearest, rate) == speed as f32 {
            return Some(nearest);
        }
        Some(rate.duration_in_frames(duration))
    }

    pub(super) fn update_playback_duration(
        &mut self,
        rate: FrameRate,
    ) -> Result<(), TimelineEditError> {
        if let Some(duration) = self.playing_duration(rate) {
            Self::validate_interval(self.start, duration)?;
            let old_duration = self.duration;
            self.duration = duration;
            self.resize_animations(self.start, old_duration, ResizeMode::Stretch);
        }
        Ok(())
    }

    /// Extend a runtime scene placement without changing its playback speed.
    pub(crate) fn extend_duration(&mut self, extra: Frame) {
        self.duration = self.duration.saturating_add(extra).max(Frame::ONE);
    }

    fn source_speed_bounds(&self) -> (f64, f64) {
        let (min, max) = self
            .schema()
            .and_then(|schema| schema.property(&schema.playback()?.playback_speed))
            .and_then(|property| {
                let scalar = property.single_scalar()?;
                scalar.constraints().bounds(&scalar.ty())
            })
            .unwrap_or((TimeMapping::MIN_SPEED, TimeMapping::MAX_SPEED));
        (
            min.max(TimeMapping::MIN_SPEED),
            max.min(TimeMapping::MAX_SPEED),
        )
    }

    pub(crate) fn left_extension(&self, rate: FrameRate) -> Option<Frame> {
        let mapping = self.source_mapping()?;
        if mapping.speed() == 0. {
            return None;
        }
        let extension = mapping.source_offset() / mapping.speed();
        Some(Frame::new(extension.frames(rate).floor() as i128))
    }

    pub(crate) fn stretch_duration_bounds(&self, rate: FrameRate) -> Option<(Frame, Frame)> {
        if self.source_mapping()?.speed() == 0. {
            return None;
        }
        let span = self.source_duration()?.frames(rate);
        let (min, max) = self.source_speed_bounds();
        let shortest = Frame::new((span / max).ceil() as i128);
        let longest = if min == 0. {
            Frame::MAX_POSITION
        } else {
            Frame::new((span / min).floor() as i128)
        };
        Some((shortest.min(self.duration), longest.max(self.duration)))
    }

    fn write_source_mapping(&mut self, mapping: TimeMapping, span: Time) -> Option<()> {
        let schema = self.schema_arc()?.clone();
        let playback = schema.playback()?;
        let values = [
            (
                &playback.source_start,
                ScalarValue::F32(mapping.source_offset().get() as f32),
            ),
            (&playback.source_duration, ScalarValue::F64(span.get())),
            (
                &playback.playback_speed,
                ScalarValue::F32(mapping.speed() as f32),
            ),
        ]
        .map(|(id, value)| {
            let property = schema.property(id).expect("validated playback property");
            (property, PropertyCoord::SINGLE, value)
        });
        self.properties.set_constants(values).ok()
    }

    pub(crate) fn resize_to(
        &mut self,
        start: Frame,
        duration: Frame,
        mode: ResizeMode,
        rate: FrameRate,
    ) -> Option<()> {
        Self::validate_interval(start, duration).ok()?;
        let old_start = self.start;
        let old_duration = self.duration();
        if let Some(mapping) = self.source_mapping()
            && mapping.speed() > 0.
        {
            let speed = mapping.speed();
            let span = self.source_duration()?;
            let (offset, speed, span) = match mode {
                ResizeMode::Stretch => (
                    mapping.source_offset(),
                    stretch_speed(span, duration, rate),
                    span,
                ),
                ResizeMode::Trim => {
                    let shift = Time::from_frame(start - old_start, rate) * speed;
                    // Only a left trim of a partial final frame retains its tail.
                    let keep_tail = start + duration == self.end_exclusive()
                        && stretch_speed(span, old_duration, rate) != speed as f32;
                    let span = if keep_tail {
                        span - shift
                    } else {
                        Time::from_frame(duration, rate) * speed
                    };
                    (
                        (mapping.source_offset() + shift).max(Time::ZERO),
                        speed as f32,
                        span,
                    )
                }
            };
            self.write_source_mapping(TimeMapping::new(offset, speed).ok()?, span)?;
        }
        self.duration = duration;
        self.start = start;
        self.resize_animations(old_start, old_duration, mode);
        Some(())
    }

    pub(crate) fn retimed(
        &self,
        previous_rate: FrameRate,
        frame_rate: FrameRate,
    ) -> Result<Self, ProjectSettingsError> {
        let start = retime_frame(self.start(), previous_rate, frame_rate)?;
        let previous_duration = self.duration();
        let duration = match self.playing_duration(frame_rate) {
            Some(duration) => duration,
            None => retime_frame(self.end_exclusive(), previous_rate, frame_rate)?
                .checked_sub(start)
                .filter(|duration| *duration > Frame::ZERO)
                .ok_or(ProjectSettingsError::ItemBelowFrame { item_id: self.id })?,
        };
        let mut item = self.clone();
        item.start = start;
        item.duration = duration;
        item.resize_animations(self.start, previous_duration, ResizeMode::Stretch);
        item.validate_playback(frame_rate)
            .map_err(|error| ProjectSettingsError::InvalidItem {
                item_id: self.id,
                source: Box::new(error),
            })?;
        Ok(item)
    }
}

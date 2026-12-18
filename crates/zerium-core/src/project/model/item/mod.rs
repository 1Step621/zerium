mod blend_mode;
mod effect;
mod media;
mod properties;

use std::sync::Arc;

pub use self::blend_mode::BlendMode;
use crate::{
    media::TimeMapping,
    plugin::{EffectSchema, ItemSchema},
    project::{
        PropertyOverride, ResizeMode, SceneDefinition, TimelineEditError,
        animation::{AnimationClock, RepeatMode, ScalarTrack},
        model::{
            EffectInstanceId, ItemId, ProjectSettingsError, SceneDefinitions, SceneId,
            properties::{PropertyValues, Scalar},
            retime_frame,
        },
    },
    property::{PropertyCoord, ScalarValue},
    time::{Frame, FrameRate, Time},
};

const DEFAULT_ITEM_DURATION: Time = Time::new(5.).unwrap();

/// Placement and property overrides for a new item.
pub struct ItemCreation {
    pub start: Frame,
    /// Omission uses the default placement length (five seconds).
    pub duration: Option<Frame>,
    pub overrides: Vec<PropertyOverride>,
}

/// A new timeline interval for an existing item.
pub struct ItemInterval {
    pub item_id: ItemId,
    pub start: Frame,
    pub duration: Frame,
}

#[derive(Clone, PartialEq, Eq)]
pub enum ItemSource {
    Plugin { plugin_id: String, item_id: String },
    Scene(SceneId),
}

#[derive(Clone, Debug, PartialEq)]
pub enum TimelineItemKind {
    Plugin {
        plugin_id: String,
        schema: Arc<ItemSchema>,
    },
    Scene {
        scene_id: SceneId,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct TimelineItem {
    id: ItemId,
    hidden: bool,
    start: Frame,
    duration: Frame,
    blend_mode: BlendMode,
    kind: TimelineItemKind,
    properties: PropertyValues,
    effects: Vec<EffectInstance>,
}

/// An effect and its authored property values belong to a single item's stack.
#[derive(Clone, Debug, PartialEq)]
pub struct EffectInstance {
    id: EffectInstanceId,
    hidden: bool,
    plugin_id: String,
    schema: Arc<EffectSchema>,
    properties: PropertyValues,
}

impl TimelineItem {
    pub fn id(&self) -> ItemId {
        self.id
    }

    pub fn is_hidden(&self) -> bool {
        self.hidden
    }

    pub fn blend_mode(&self) -> BlendMode {
        self.blend_mode
    }

    pub fn kind(&self) -> &TimelineItemKind {
        &self.kind
    }

    pub fn effects(&self) -> &[EffectInstance] {
        &self.effects
    }

    pub(crate) fn toggle_visibility(&mut self) {
        self.hidden = !self.hidden;
    }

    pub(crate) fn set_blend_mode(&mut self, mode: BlendMode) {
        self.blend_mode = mode;
    }

    pub(crate) fn extend_duration(&mut self, extra: Frame) {
        self.duration = self.duration.saturating_add(extra).max(Frame::ONE);
    }

    pub(crate) fn properties(&self) -> &PropertyValues {
        &self.properties
    }

    pub(crate) fn from_project(
        interval: ItemInterval,
        hidden: bool,
        blend_mode: BlendMode,
        kind: TimelineItemKind,
        properties: PropertyValues,
        effects: Vec<EffectInstance>,
        frame_rate: FrameRate,
    ) -> Result<Self, TimelineEditError> {
        let item = Self {
            id: interval.item_id,
            start: interval.start,
            duration: interval.duration,
            hidden,
            blend_mode,
            kind,
            properties,
            effects,
        };
        if !item.effects.is_empty() {
            item.require_visual()?;
        }
        item.validate_playback(frame_rate)?;
        Ok(item)
    }

    pub(crate) fn reconcile_bindings(
        &mut self,
        scene: &SceneDefinition,
        scenes: &SceneDefinitions,
    ) {
        scene.reconcile_bindings(&mut self.properties, |id| match &self.kind {
            TimelineItemKind::Plugin { schema, .. } => schema.property(id),
            TimelineItemKind::Scene { scene_id } => {
                Some(scenes.get(scene_id)?.argument(id)?.input_schema())
            }
        });
        for effect in &mut self.effects {
            effect.reconcile_bindings(scene);
        }
    }

    pub(crate) fn remap_scene(
        &mut self,
        ids: &std::collections::HashMap<SceneId, SceneId>,
    ) -> Result<(), TimelineEditError> {
        if let TimelineItemKind::Scene { scene_id } = &mut self.kind {
            *scene_id = *ids
                .get(scene_id)
                .ok_or(TimelineEditError::SceneNotFound(*scene_id))?;
        }
        Ok(())
    }

    pub(crate) fn renew_ids(&mut self) {
        self.id = ItemId::new();
        for effect in &mut self.effects {
            effect.id = EffectInstanceId::new();
        }
    }

    fn effect_mut(&mut self, id: EffectInstanceId) -> Option<&mut EffectInstance> {
        self.effects.iter_mut().find(|effect| effect.id == id)
    }

    pub(crate) fn plugin(
        plugin_id: &str,
        schema: Arc<ItemSchema>,
        initial: ItemCreation,
        frame_rate: FrameRate,
    ) -> Result<Self, TimelineEditError> {
        let ItemCreation {
            start,
            duration,
            overrides,
        } = initial;

        let properties = PropertyValues::for_plugin(
            schema.properties(),
            schema.inputs(),
            frame_rate,
            overrides,
        )?;
        let duration =
            duration.unwrap_or_else(|| frame_rate.duration_in_frames(DEFAULT_ITEM_DURATION));
        let item = Self {
            id: ItemId::new(),
            hidden: false,
            start,
            duration,
            blend_mode: BlendMode::Normal,
            kind: TimelineItemKind::Plugin {
                plugin_id: plugin_id.to_owned(),
                schema,
            },
            properties,
            effects: Vec::new(),
        };
        item.validate_playback(frame_rate)?;
        Ok(item)
    }

    pub(crate) fn scene_instance(
        id: ItemId,
        start: Frame,
        duration: Frame,
        scene_id: SceneId,
        properties: PropertyValues,
    ) -> Self {
        Self {
            id,
            hidden: false,
            start,
            duration,
            blend_mode: BlendMode::Normal,
            kind: TimelineItemKind::Scene { scene_id },
            properties,
            effects: Vec::new(),
        }
    }

    pub fn schema(&self) -> Option<&ItemSchema> {
        self.schema_arc().map(AsRef::as_ref)
    }

    fn schema_arc(&self) -> Option<&Arc<ItemSchema>> {
        match &self.kind {
            TimelineItemKind::Plugin { schema, .. } => Some(schema),
            TimelineItemKind::Scene { .. } => None,
        }
    }

    pub fn plugin_id(&self) -> Option<&str> {
        match &self.kind {
            TimelineItemKind::Plugin { plugin_id, .. } => Some(plugin_id),
            TimelineItemKind::Scene { .. } => None,
        }
    }

    pub fn item_id(&self) -> Option<&str> {
        Some(self.schema()?.id())
    }

    pub const fn scene_id(&self) -> Option<SceneId> {
        match self.kind {
            TimelineItemKind::Plugin { .. } => None,
            TimelineItemKind::Scene { scene_id } => Some(scene_id),
        }
    }

    pub fn animation_clock(&self, track: &ScalarTrack, rate: FrameRate) -> AnimationClock {
        AnimationClock::new(self.start(), track, rate)
    }

    pub fn start(&self) -> Frame {
        self.start
    }

    pub fn duration(&self) -> Frame {
        self.duration
    }

    fn try_playback(
        &self,
        rate: FrameRate,
    ) -> Result<crate::media::MediaPlayback, TimelineEditError> {
        let item_duration = Time::from_frame(self.duration, rate);
        match self.schema().and_then(|schema| schema.playback()) {
            Some(playback) => playback
                .resolve(|id| self.authored_initial_value(id), item_duration)
                .map_err(Into::into),
            None => Ok(crate::media::MediaPlayback::new(
                TimeMapping::default(),
                crate::media::MediaEndBehavior::Stop,
                item_duration,
            )),
        }
    }

    pub(crate) fn playback(&self, rate: FrameRate) -> crate::media::MediaPlayback {
        self.try_playback(rate).expect("validated item playback")
    }

    /// A standalone body property's constant, first key, or binding fallback.
    pub fn authored_initial_value(&self, id: &str) -> Option<&ScalarValue> {
        self.properties
            .property(id)?
            .single_component()
            .map(Scalar::initial_value)
    }

    fn source_mapping(&self) -> Option<TimeMapping> {
        self.schema()?
            .playback()?
            .mapping(|id| self.authored_initial_value(id))
            .ok()
    }

    pub(crate) fn validate_interval(
        start: Frame,
        duration: Frame,
    ) -> Result<(), TimelineEditError> {
        if start < Frame::ZERO
            || duration < Frame::ONE
            || start
                .checked_add(duration)
                .is_none_or(|end| end > Frame::MAX_POSITION)
        {
            return Err(TimelineEditError::PlacementUnavailable);
        }
        Ok(())
    }

    pub(crate) fn validate_playback(
        &self,
        rate: FrameRate,
    ) -> Result<(), crate::project::TimelineEditError> {
        Self::validate_interval(self.start, self.duration)?;
        self.try_playback(rate)?;
        Ok(())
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
        let extension = mapping.source_offset() / mapping.speed();
        Some(Frame::new(extension.frames(rate).floor() as i128))
    }

    pub(crate) fn stretch_duration_bounds(&self) -> Option<(Frame, Frame)> {
        let span = self.duration.get() as f64 * self.source_mapping()?.speed();
        let (min, max) = self.source_speed_bounds();
        Some((
            Frame::new((span / max).ceil() as i128),
            Frame::new((span / min).floor() as i128),
        ))
    }

    pub(crate) fn move_to(&mut self, start: Frame) {
        self.start = start;
    }

    fn write_source_mapping(&mut self, mapping: TimeMapping) -> Option<()> {
        let schema = self.schema_arc()?.clone();
        let playback = schema.playback()?;
        let values = [
            (&playback.source_start, mapping.source_offset().get()),
            (&playback.playback_speed, mapping.speed()),
        ]
        .map(|(id, value)| {
            let property = schema.property(id).expect("validated playback property");
            (
                property,
                PropertyCoord::SINGLE,
                ScalarValue::F32(value as f32),
            )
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
        if let Some(mapping) = self.source_mapping() {
            let (offset, speed) = match mode {
                ResizeMode::Stretch => (
                    mapping.source_offset(),
                    (mapping.speed() * old_duration.get() as f64 / duration.get() as f64) as f32,
                ),
                ResizeMode::Trim => (
                    (mapping.source_offset()
                        + Time::from_frame(start - old_start, rate) * mapping.speed())
                    .max(Time::ZERO),
                    mapping.speed() as f32,
                ),
            };
            self.write_source_mapping(TimeMapping::new(offset, speed).ok()?)?;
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
        let end = retime_frame(self.end_exclusive(), previous_rate, frame_rate)?;
        let duration = end
            .checked_sub(start)
            .filter(|duration| *duration > Frame::ZERO)
            .ok_or(ProjectSettingsError::ItemBelowFrame { item_id: self.id })?;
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

    fn resize_animations(
        &mut self,
        previous_start: Frame,
        previous_duration: Frame,
        mode: ResizeMode,
    ) {
        let offset = self.start - previous_start;
        let duration = self.duration;
        if offset == Frame::ZERO && previous_duration == duration {
            return;
        }
        let update = |track: &mut ScalarTrack| {
            let repeat = track.repeat();
            match mode {
                ResizeMode::Trim if repeat.mode() != RepeatMode::None => {
                    track.set_repeat(repeat.shifted(offset), duration);
                }
                ResizeMode::Trim => {
                    track.trim(offset, (duration - Frame::ONE).max(Frame::ONE));
                }
                ResizeMode::Stretch => {
                    track.set_repeat(repeat.scaled(duration, previous_duration), duration);
                }
            }
        };
        self.properties.visit_tracks(update);
        for effect in &mut self.effects {
            effect.properties.visit_tracks(update);
        }
    }

    /// First frame after the item.
    pub fn end_exclusive(&self) -> Frame {
        self.start().saturating_add(self.duration())
    }

    pub fn contains(&self, frame: Frame) -> bool {
        frame >= self.start() && frame < self.end_exclusive()
    }
}

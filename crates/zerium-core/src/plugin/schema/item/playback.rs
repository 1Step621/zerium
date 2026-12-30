//! One item-wide playback declaration, shared by its visual and audio inputs.
use std::{borrow::Borrow, collections::HashSet};

use serde::Deserialize;

use crate::{
    media::{
        MediaEndBehavior, MediaInputReference, MediaPlayback, MediaPlaybackError, TimeMapping,
    },
    plugin::{ItemSchema, PluginError, TextureInput, schema::validation::PropertyReferences},
    property::{ScalarPropertyType, ScalarValue},
    time::Time,
};

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ItemPlaybackSchema {
    pub source: MediaInputReference,
    pub source_start: String,
    pub source_duration: String,
    pub playback_speed: String,
    pub end_behavior: String,
}

impl ItemPlaybackSchema {
    pub(crate) fn span<V: Borrow<ScalarValue>>(
        &self,
        value: impl Fn(&str) -> Option<V>,
    ) -> Result<Time, MediaPlaybackError> {
        value(&self.source_duration)
            .and_then(|v| v.borrow().as_number())
            .and_then(Time::new)
            .filter(|span| *span > Time::ZERO && span.to_duration().is_some())
            .ok_or(MediaPlaybackError::InvalidSourceRange)
    }

    pub(crate) fn mapping<V: Borrow<ScalarValue>>(
        &self,
        value: impl Fn(&str) -> Option<V>,
    ) -> Result<TimeMapping, MediaPlaybackError> {
        let number = |id: &str| value(id)?.borrow().as_f32();
        TimeMapping::new(
            Time::new(f64::from(
                number(&self.source_start).ok_or(MediaPlaybackError::InvalidSourceRange)?,
            ))
            .ok_or(MediaPlaybackError::InvalidSourceRange)?,
            number(&self.playback_speed).ok_or(MediaPlaybackError::InvalidSpeed)?,
        )
    }

    pub(crate) fn resolve<V: Borrow<ScalarValue>>(
        &self,
        value: impl Fn(&str) -> Option<V>,
        item_duration: Time,
    ) -> Result<MediaPlayback, MediaPlaybackError> {
        if item_duration <= Time::ZERO {
            return Err(MediaPlaybackError::InvalidSourceRange);
        }
        self.span(&value)?;
        let end = match value(&self.end_behavior).and_then(|v| v.borrow().as_enum()) {
            Some(0) => MediaEndBehavior::Stop,
            Some(1) => MediaEndBehavior::Loop,
            Some(2) => MediaEndBehavior::Hold,
            _ => return Err(MediaPlaybackError::InvalidEndBehavior),
        };
        Ok(MediaPlayback::new(self.mapping(value)?, end, item_duration))
    }

    pub(crate) fn validate(&self, item: &ItemSchema) -> Result<(), PluginError> {
        let found = match &self.source {
            MediaInputReference::Media(id) => item.inputs().iter().any(|input| {
                if let TextureInput::Media { id: input_id, .. } = input {
                    input_id == id
                } else {
                    false
                }
            }),
            MediaInputReference::Audio(id) => item.audio_input(id).is_some(),
        };
        if !found {
            return Err(PluginError::InvalidDefinition(format!(
                "item '{}' playback source was not found",
                item.id()
            )));
        }
        let context = format!("item '{}' playback", item.id());
        let references = PropertyReferences::new(&context, item.properties());
        let mut ids = HashSet::new();
        for id in [&self.source_start, &self.playback_speed] {
            references.check(
                id,
                "a distinct f32 without animation or scene bindings",
                |property| {
                    ids.insert(id)
                        && property.single_scalar().is_some_and(|scalar| {
                            scalar.ty() == ScalarPropertyType::F32 && scalar.is_static()
                        })
                },
            )?;
        }
        references.check(
            &self.source_duration,
            "an f64 without animation or scene bindings",
            |property| {
                property.single_scalar().is_some_and(|scalar| {
                    scalar.ty() == ScalarPropertyType::F64 && scalar.is_static()
                })
            },
        )?;
        references.check(
            &self.end_behavior,
            "an enum [0, 1, 2] without animation or scene bindings",
            |property| {
                property
                    .single_scalar()
                    .is_some_and(|scalar| scalar.has_enum_values(&[0, 1, 2]) && scalar.is_static())
            },
        )?;
        self.resolve(
            |id| Some(item.property(id)?.single_scalar()?.default_value()),
            Time::new(1.).unwrap(),
        )
        .map_err(|error| PluginError::Playback {
            owner: context.clone(),
            source: error,
        })?;
        Ok(())
    }
}

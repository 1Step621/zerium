//! Restore the source span as a double-precision playback property.
use serde::Deserialize;
use serde_json::Value;

use super::{Migration, ProjectError, entries, frame_rate, invalid_format};
use crate::{
    plugin::PluginRegistry,
    project::{
        Scalar, TimelineItemKind,
        persistence::{items::ProjectItemKind, properties::StoredProperties},
    },
    property::ScalarValue,
    time::{Frame, FrameRate, Time},
};

pub(super) fn migrate(migration: &mut Migration<'_>) -> Result<(), ProjectError> {
    let rate = frame_rate(&migration.file)?;
    for scene in entries(migration.file.get_mut("scenes"), "scenes")? {
        items(scene.get_mut("items"), migration.plugins, rate)?;
    }
    if let Some(pockets) = migration.file.get_mut("pockets") {
        for pocket in entries(Some(pockets), "pockets")? {
            items(pocket.get_mut("items"), migration.plugins, rate)?;
        }
    }
    Ok(())
}

fn items(
    items: Option<&mut Value>,
    plugins: &PluginRegistry,
    rate: FrameRate,
) -> Result<(), ProjectError> {
    for item in entries(items, "items")? {
        let kind = ProjectItemKind::deserialize(&item["kind"]).map_err(invalid_format)?;
        let TimelineItemKind::Plugin { schema, .. } = kind.resolve(plugins)? else {
            continue;
        };
        let Some(playback) = schema.playback() else {
            continue;
        };
        let mut properties =
            StoredProperties::deserialize_object(&item["properties"]).map_err(invalid_format)?;
        let frames = Frame::deserialize(&item["duration"]).map_err(invalid_format)?;
        let speed = playback
            .mapping(|id| match properties.item.get(id) {
                Some(values) => Some(values.first()?.first()?.initial_value().clone()),
                None => Some(schema.property(id)?.single_scalar()?.default_value()),
            })
            .map_err(ProjectError::Playback)?
            .speed();
        if speed == 0. {
            return Err(ProjectError::InvalidData(
                "Invalid legacy playback speed".into(),
            ));
        }
        let interval = Time::from_frame(frames, rate) * speed;
        let span = properties
            .item
            .entry(playback.source_duration.clone())
            .or_insert_with(|| vec![vec![Scalar::Constant(ScalarValue::F64(interval.get()))]]);
        if let [element] = span.as_mut_slice()
            && let [Scalar::Constant(value)] = element.as_mut_slice()
            && let ScalarValue::F32(seconds) = *value
        {
            // Recover exact frame boundaries while preserving fractional tails.
            *value = ScalarValue::F64(if seconds == interval.get() as f32 {
                interval.get()
            } else {
                f64::from(seconds)
            });
        }
        item["properties"] = serde_json::to_value(properties).map_err(invalid_format)?;
    }
    Ok(())
}

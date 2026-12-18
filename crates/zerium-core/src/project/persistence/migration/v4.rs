//! Version 4 → 5: restore source settings to ordinary authored properties.
use serde_json::{Map, Value, json};

use super::{
    Migration,
    v3::{plugin_item_ids, retime_animations, visit_items},
    v10::{duration_for_span, frame_rate, source_duration_property},
};
use crate::{
    media::TimeMapping,
    plugin::PluginRegistry,
    project::persistence::ProjectError,
    time::{Frame, FrameRate, Time},
};

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Timing {
    start: Frame,
    duration: Frame,
    source: Option<SourceClock>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct SourceClock {
    offset: Time,
    speed: f32,
}

pub(crate) fn migrate(migration: &mut Migration<'_>) -> Result<(), ProjectError> {
    let rate = frame_rate(&migration.file)?;
    let plugins = migration.plugins;
    visit_items(&mut migration.file, |item| {
        migrate_item(item, plugins, rate)
    })?;
    migration.format_version = 5;
    Ok(())
}

fn migrate_item(
    item: &mut Map<String, Value>,
    plugins: &PluginRegistry,
    rate: FrameRate,
) -> Result<(), ProjectError> {
    let timing: Timing = serde_json::from_value(
        item.remove("timing")
            .ok_or_else(|| ProjectError::InvalidData("Missing clip timing".into()))?,
    )
    .map_err(|source| ProjectError::InvalidFormat {
        message: "Invalid clip timing".into(),
        source,
    })?;
    if !(Frame::ZERO..=Frame::MAX_POSITION).contains(&timing.start)
        || !(Frame::ONE..=Frame::MAX_POSITION).contains(&timing.duration)
    {
        return Err(ProjectError::InvalidData(
            "Invalid legacy item timing".into(),
        ));
    }
    item.insert("start".into(), Value::from(timing.start.get() as u64));
    let Some(source) = timing.source else {
        item.insert("duration".into(), Value::from(timing.duration.get() as u64));
        return Ok(());
    };
    let kind = item
        .get("kind")
        .ok_or_else(|| ProjectError::InvalidData("Missing item kind".into()))?;
    let (plugin_id, item_id) = plugin_item_ids(kind)?;
    let schema = plugins
        .item(plugin_id, item_id)
        .ok_or_else(|| ProjectError::InvalidData("Playback plugin not found".into()))?;
    let playback = schema
        .playback()
        .ok_or_else(|| ProjectError::InvalidData("Playback declaration not found".into()))?;
    let duration_property = source_duration_property(plugin_id, item_id)?;
    // This version authored source times as f32; quantize at its file boundary.
    let offset = Time::new(f64::from(source.offset.get() as f32))
        .ok_or_else(|| ProjectError::InvalidData("Invalid source offset".into()))?;
    let mapping = TimeMapping::new(offset, source.speed).map_err(ProjectError::Playback)?;
    let span = Time::from_frame(timing.duration, rate) * mapping.speed();
    let span = Time::new(f64::from(span.get() as f32))
        .ok_or_else(|| ProjectError::InvalidData("Invalid legacy source duration".into()))?;
    let duration = duration_for_span(span, mapping.speed(), rate)?;
    retime_animations(item, timing.duration, duration)?;
    let properties = item
        .entry("properties")
        .or_insert_with(|| Value::Object(Map::new()))
        .as_object_mut()
        .ok_or_else(|| ProjectError::InvalidData("Invalid properties".into()))?;
    for (id, value) in [
        (
            playback.source_start.as_str(),
            mapping.source_offset().get(),
        ),
        (duration_property, span.get()),
        (playback.playback_speed.as_str(), mapping.speed()),
    ] {
        properties.insert(id.to_owned(), json!({"f32": value as f32}));
    }
    Ok(())
}

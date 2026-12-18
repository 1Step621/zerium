//! Versions 2–3 → 5: keep authored playback properties and discard derived state.
use serde_json::{Map, Value};

use crate::{
    plugin::PluginRegistry,
    project::persistence::{ProjectError, migration::Migration},
    time::{Frame, FrameRate},
};

pub(super) fn migrate(migration: &mut Migration<'_>) -> Result<(), ProjectError> {
    let file = &mut migration.file;
    let plugins = migration.plugins;
    let rate = super::ordinals_to_v12::frame_rate(file)?;
    file.remove("media_cache");
    visit_items(file, |item| migrate_item(item, plugins, rate))
}

pub(super) fn visit_items(
    file: &mut Map<String, Value>,
    mut visit: impl FnMut(&mut Map<String, Value>) -> Result<(), ProjectError>,
) -> Result<(), ProjectError> {
    fn visit_list(
        value: Option<&mut Value>,
        visit: &mut impl FnMut(&mut Map<String, Value>) -> Result<(), ProjectError>,
    ) -> Result<(), ProjectError> {
        for item in value
            .and_then(Value::as_array_mut)
            .ok_or_else(|| ProjectError::InvalidData("Missing items".into()))?
        {
            let item = item
                .as_object_mut()
                .ok_or_else(|| ProjectError::InvalidData("Invalid item".into()))?;
            visit(item)?;
        }
        Ok(())
    }

    visit_list(file.get_mut("items"), &mut visit)?;
    if let Some(scenes) = file.get_mut("scenes").and_then(Value::as_array_mut) {
        for scene in scenes {
            visit_list(scene.get_mut("items"), &mut visit)?;
        }
    }
    Ok(())
}

fn migrate_item(
    item: &mut Map<String, Value>,
    plugins: &PluginRegistry,
    rate: FrameRate,
) -> Result<(), ProjectError> {
    let old_duration = item
        .get("duration")
        .and_then(Value::as_u64)
        .filter(|frames| *frames > 0)
        .map(Frame::new)
        .ok_or_else(|| ProjectError::InvalidData("Invalid item duration".into()))?;
    let kind = item
        .get("kind")
        .ok_or_else(|| ProjectError::InvalidData("Missing item kind".into()))?;
    if kind.get("type").and_then(Value::as_str) == Some("plugin") {
        let (plugin_id, item_id) = plugin_item_ids(kind)?;
        let schema = plugins
            .item(plugin_id, item_id)
            .ok_or_else(|| ProjectError::InvalidData("Item plugin not found".into()))?;
        if schema.playback().is_some() {
            let source_duration_property =
                super::ordinals_to_v12::source_duration_property(plugin_id, item_id)?;
            let duration =
                super::ordinals_to_v12::duration(item, &schema, source_duration_property, rate)?;
            retime_animations(item, old_duration, duration)?;
            item.remove("duration");
        }
    }
    Ok(())
}

pub(super) fn plugin_item_ids(kind: &Value) -> Result<(&str, &str), ProjectError> {
    let plugin = kind
        .get("plugin_id")
        .and_then(Value::as_str)
        .ok_or_else(|| ProjectError::InvalidData("Missing plugin ID".into()))?;
    let item = kind
        .get("item_id")
        .and_then(Value::as_str)
        .ok_or_else(|| ProjectError::InvalidData("Missing item ID".into()))?;
    Ok((plugin, item))
}

// These versions keep numeric paths and a separate interpolation array.
// Only key timing changes here; later migrations convert their representation.
pub(super) fn retime_animations(
    item: &mut Map<String, Value>,
    old: Frame,
    duration: Frame,
) -> Result<(), ProjectError> {
    if old == duration {
        return Ok(());
    }
    retime_owner_animations(item, old, duration)?;
    if let Some(effects) = item.get_mut("effects").and_then(Value::as_array_mut) {
        for effect in effects {
            let effect = effect
                .as_object_mut()
                .ok_or_else(|| ProjectError::InvalidData("Invalid effect".into()))?;
            retime_owner_animations(effect, old, duration)?;
        }
    }
    Ok(())
}

fn retime_owner_animations(
    owner: &mut Map<String, Value>,
    old: Frame,
    duration: Frame,
) -> Result<(), ProjectError> {
    let animations = owner
        .get_mut("animations")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| ProjectError::InvalidData("Invalid animations".into()))?;
    let old_span = (old.get() as u64).saturating_sub(1).max(1);
    let new_span = (duration.get() as u64).saturating_sub(1).max(1);
    for animation in animations {
        let track = animation
            .get_mut("track")
            .and_then(Value::as_object_mut)
            .ok_or_else(|| ProjectError::InvalidData("Invalid animation track".into()))?;
        match track
            .get("repeat")
            .and_then(|repeat| repeat.get("mode"))
            .and_then(Value::as_str)
        {
            Some("loop" | "ping_pong") => continue,
            Some("none") => {}
            _ => {
                return Err(ProjectError::InvalidData(
                    "Invalid animation repeat mode".into(),
                ));
            }
        }
        let stops = track
            .get("stops")
            .and_then(Value::as_array)
            .ok_or_else(|| ProjectError::InvalidData("Invalid animation stops".into()))?;
        let interpolations = track
            .get("interpolations")
            .and_then(Value::as_array)
            .ok_or_else(|| ProjectError::InvalidData("Invalid animation interpolations".into()))?;
        if track.get("span_frames").and_then(Value::as_u64) != Some(old_span)
            || stops.len() < 2
            || interpolations.len() + 1 != stops.len()
            || stops[0].get("frame").and_then(Value::as_u64) != Some(0)
            || stops
                .last()
                .and_then(|stop| stop.get("frame"))
                .and_then(Value::as_u64)
                != Some(old_span)
        {
            return Err(ProjectError::InvalidData(
                "Invalid legacy animation interval".into(),
            ));
        }
        let mut keys: Vec<(Value, Value)> = Vec::with_capacity(stops.len());
        let mut previous_frame = None;
        for (index, stop) in stops.iter().enumerate() {
            let frame = stop
                .get("frame")
                .and_then(Value::as_u64)
                .filter(|frame| {
                    *frame <= old_span && previous_frame.is_none_or(|previous| *frame > previous)
                })
                .ok_or_else(|| ProjectError::InvalidData("Invalid animation key frame".into()))?;
            previous_frame = Some(frame);
            // Freeze this format's integer rounding independently of runtime retiming.
            let frame = ((u128::from(frame) * u128::from(new_span) + u128::from(old_span) / 2)
                / u128::from(old_span)) as u64;
            let mut stop = stop.clone();
            stop["frame"] = Value::from(frame);
            let curve = interpolations.get(index).cloned().unwrap_or(Value::Null);
            if let Some(previous) = keys.last_mut()
                && previous.0["frame"].as_u64() == Some(frame)
            {
                // Interior keys win collisions; the final endpoint cannot replace one.
                if index + 1 < stops.len() {
                    *previous = (stop, curve);
                }
            } else {
                keys.push((stop, curve));
            }
        }
        let curves = keys
            .iter()
            .take(keys.len() - 1)
            .map(|(_, curve)| curve.clone())
            .collect();
        track.insert("interpolations".into(), Value::Array(curves));
        track.insert(
            "stops".into(),
            Value::Array(keys.into_iter().map(|(stop, _)| stop).collect()),
        );
        track.insert("span_frames".into(), Value::from(new_span));
    }
    Ok(())
}

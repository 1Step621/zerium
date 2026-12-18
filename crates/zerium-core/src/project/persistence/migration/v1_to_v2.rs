//! Version 1 → 2: normalize scene arguments and keyframe timing.
use serde::Deserialize;
use serde_json::Value;

use crate::{
    project::{
        SceneVariable,
        animation::{AnimationRepeat, RepeatMode},
        persistence::{ProjectError, invalid_format, migration::Migration},
    },
    property::PropertySchema,
    time::Frame,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Argument {
    schema: Value,
    bindings: Vec<Value>,
}

pub(super) fn migrate(migration: &mut Migration<'_>) -> Result<(), ProjectError> {
    let scenes = migration
        .file
        .get_mut("scenes")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| ProjectError::InvalidData("Project scenes are missing".into()))?;
    for scene in scenes {
        let scene = scene
            .as_object_mut()
            .ok_or_else(|| ProjectError::InvalidData("Invalid scene".into()))?;
        let Some(arguments) = scene.remove("arguments") else {
            continue;
        };
        if scene.contains_key("variables") {
            return Err(ProjectError::InvalidData(
                "Scene cannot contain both arguments and variables".into(),
            ));
        }
        let name = scene
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| ProjectError::InvalidData("Scene name is missing".into()))?;
        let arguments: Vec<Argument> =
            serde_json::from_value(arguments).map_err(|error| ProjectError::InvalidFormat {
                message: format!("Invalid Zerium file format: {error}"),
                source: error,
            })?;
        let variables = arguments
            .into_iter()
            .map(
                |Argument {
                     mut schema,
                     bindings,
                 }| {
                    if let Some(ui) = schema.get_mut("ui").and_then(Value::as_object_mut) {
                        ui.remove("visible");
                    }
                    // Carry legacy color bounds as raw limits until ordinal IDs are converted.
                    let color_limits = schema
                        .as_object_mut()
                        .filter(|schema| {
                            schema.get("type").and_then(Value::as_str) == Some("color")
                        })
                        .and_then(|schema| schema.remove("constraints"));
                    super::v13_to_v14::normalize_editor(&mut schema)?;
                    let schema = PropertySchema::deserialize(schema).map_err(invalid_format)?;
                    let id = schema.id().to_owned();
                    let variable = SceneVariable::argument(schema).ok_or_else(|| {
                        ProjectError::InvalidData(format!(
                            "Scene '{name}' argument '{id}' cannot be migrated"
                        ))
                    })?;
                    let mut variable = serde_json::to_value(variable).map_err(|error| {
                        ProjectError::InvalidFormat {
                            message: "Invalid legacy scene variable".into(),
                            source: error,
                        }
                    })?;
                    if let Some(limits) = color_limits {
                        variable["source"]["limits"] = limits;
                    }
                    // Bindings retain their numeric IDs until the UUID migration.
                    variable["bindings"] = Value::Array(bindings);
                    Ok::<_, ProjectError>(variable)
                },
            )
            .collect::<Result<Vec<_>, _>>()?;
        scene.insert(
            "variables".into(),
            serde_json::to_value(variables).map_err(|error| ProjectError::InvalidFormat {
                message: format!("Invalid Zerium file format: {error}"),
                source: error,
            })?,
        );
    }
    super::v2_to_v5::visit_items(&mut migration.file, |item| {
        let duration = Frame::deserialize(item.get("duration").unwrap_or(&Value::Null))
            .map_err(invalid_format)?;
        migrate_tracks(item.get_mut("animations"), duration)?;
        for effect in super::entries(item.get_mut("effects"), "effects")? {
            migrate_tracks(effect.get_mut("animations"), duration)?;
        }
        Ok(())
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LegacyRepeat {
    mode: RepeatMode,
    period: f64,
    phase: f64,
}

fn migrate_tracks(animations: Option<&mut Value>, duration: Frame) -> Result<(), ProjectError> {
    for animation in super::entries(animations, "animations")? {
        let track = animation
            .get_mut("track")
            .and_then(Value::as_object_mut)
            .ok_or_else(|| ProjectError::InvalidData("Invalid animation track".into()))?;
        // Later v1 files already use integer frame positions.
        if track.contains_key("span_frames") {
            continue;
        }
        let repeat = match track.remove("repeat") {
            None => AnimationRepeat::new(RepeatMode::None, Frame::new(30), Frame::ZERO),
            Some(settings) => {
                let LegacyRepeat {
                    mode,
                    period,
                    phase,
                } = LegacyRepeat::deserialize(settings).map_err(invalid_format)?;
                if period < 1. || !(0.0..1.0).contains(&phase) {
                    return Err(ProjectError::InvalidData("Invalid animation repeat".into()));
                }
                // Phase used to be a fraction of the full cycle.
                let repeat =
                    AnimationRepeat::new(mode, Frame::new(period.round() as u64), Frame::ZERO);
                let offset = (phase * repeat.period().get() as f64).round() as u64;
                AnimationRepeat::new(mode, repeat.period(), Frame::new(offset))
            }
        };
        let span = repeat.pattern_span(duration).get() as u64;
        for stop in super::entries(track.get_mut("stops"), "animation stops")? {
            let stop = stop
                .as_object_mut()
                .ok_or_else(|| ProjectError::InvalidData("Invalid animation stop".into()))?;
            let position = stop
                .remove("position")
                .and_then(|value| value.as_f64())
                .filter(|pos| (0.0..=1.0).contains(pos) && !stop.contains_key("frame"))
                .ok_or_else(|| ProjectError::InvalidData("Invalid animation position".into()))?;
            stop.insert(
                "frame".into(),
                Value::from((position * span as f64).round() as u64),
            );
        }
        track.insert("span_frames".into(), Value::from(span));
        track.insert(
            "repeat".into(),
            serde_json::to_value(repeat).map_err(invalid_format)?,
        );
    }
    Ok(())
}

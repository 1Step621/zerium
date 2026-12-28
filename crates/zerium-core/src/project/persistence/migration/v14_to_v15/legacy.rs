//! Older row and ordinal migrations resolve property layouts before v15.
//! Only the retired properties and the old size default differ from paths.
use std::sync::LazyLock;

use serde_json::json;

use super::{BUILTIN, ProjectError};
use crate::{plugin::PluginRegistry, property::PropertySchema};

pub(super) const SIZE: [f32; 2] = [320., 240.];

pub(super) static SHAPE: LazyLock<[PropertySchema; 3]> = LazyLock::new(|| {
    let axis =
        json!({"type":"f32","default":50,"animatable":true,"constraints":{"min":0,"max":100}});
    serde_json::from_value(json!([
        {"id":"points","label":{"en-US":"Points"},"tuple":[axis,axis],
         "array":{"min_items":2,"max_items":64,"default":[[0,70],[30,25],[70,75],[100,30]]}},
        {"id":"tension","label":{"en-US":"Tension"},"type":"f32","default":0,"animatable":true,
         "constraints":{"min":-100,"max":100}},
        {"id":"closed","label":{"en-US":"Closed"},"type":"bool","default":false}
    ]))
    .expect("legacy spline properties")
});

fn properties(current: &[PropertySchema]) -> Vec<PropertySchema> {
    let size = serde_json::from_value(json!({
        "id": "size", "label": {"en-US": "Size"},
        "tuple": SIZE.map(|default| json!({"type":"f32","default":default,"animatable":true}))
    }))
    .expect("legacy spline size");
    current
        .iter()
        .filter(|p| !matches!(p.id(), "path" | "size"))
        .chain(SHAPE.iter())
        .cloned()
        .chain([size])
        .collect()
}

pub(in crate::project::persistence::migration) fn legacy_item(
    plugins: &PluginRegistry,
) -> Result<Vec<PropertySchema>, ProjectError> {
    let schema = plugins
        .item(BUILTIN, "path")
        .ok_or_else(|| ProjectError::InvalidData("Missing path item".into()))?;
    Ok(properties(schema.properties()))
}

pub(in crate::project::persistence::migration) fn legacy_effect(
    plugins: &PluginRegistry,
) -> Result<Vec<PropertySchema>, ProjectError> {
    let schema = plugins
        .effect(BUILTIN, "follow_path")
        .ok_or_else(|| ProjectError::InvalidData("Missing path effect".into()))?;
    Ok(properties(schema.properties()))
}

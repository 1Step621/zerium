//! Retire the built-in spline item and effect without changing instance IDs.
mod animation;
mod legacy;

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::Value;

use super::{Migration, ProjectError, entries, invalid_format};
use crate::{
    project::{
        Scalar,
        persistence::{
            items::{ProjectEffect, ProjectItemKind},
            properties::{StoredOwner, StoredProperties},
        },
    },
    property::ScalarValue,
    time::Frame,
};

pub(super) use legacy::{legacy_effect, legacy_item};

const BUILTIN: &str = "zerium.builtin";

pub(super) fn spline_item(plugin: &str, id: &str) -> bool {
    plugin == BUILTIN && id == "spline_path"
}

pub(super) fn spline_effect(plugin: &str, id: &str) -> bool {
    plugin == BUILTIN && id == "follow_spline"
}

pub(super) fn is_spline_item(kind: &ProjectItemKind) -> bool {
    matches!(kind, ProjectItemKind::Plugin { plugin_id, item_id } if spline_item(plugin_id, item_id))
}

pub(super) fn is_spline_effect(effect: &ProjectEffect) -> bool {
    spline_effect(&effect.plugin_id, &effect.effect_id)
}

pub(super) fn migrate(migration: &mut Migration<'_>) -> Result<(), ProjectError> {
    for scene in entries(migration.file.get_mut("scenes"), "scenes")? {
        items(scene.get_mut("items"))?;
    }
    Ok(())
}

pub(super) fn items(items: Option<&mut Value>) -> Result<(), ProjectError> {
    for item in entries(items, "items")? {
        let kind = ProjectItemKind::deserialize(&item["kind"]).map_err(invalid_format)?;
        let replace = is_spline_item(&kind);
        let mut follows = Vec::new();
        for effect in entries(item.get_mut("effects"), "effects")? {
            let entry = ProjectEffect::deserialize(&*effect).map_err(invalid_format)?;
            if is_spline_effect(&entry) {
                follows.push(entry.id());
                effect["effect_id"] = Value::from("follow_path");
            }
        }
        if !replace && follows.is_empty() {
            continue;
        }
        let duration = Frame::deserialize(&item["duration"]).map_err(invalid_format)?;
        let mut properties =
            StoredProperties::deserialize_object(&item["properties"]).map_err(invalid_format)?;
        if replace {
            item["kind"]["item_id"] = Value::from("path");
            convert(&mut properties.item, duration)?;
        }
        for id in follows {
            convert(properties.effects.entry(id).or_default(), duration)?;
        }
        item["properties"] = serde_json::to_value(properties).map_err(invalid_format)?;
    }
    Ok(())
}

fn convert(owner: &mut StoredOwner, duration: Frame) -> Result<(), ProjectError> {
    if owner.contains_key("path") {
        return Err(ProjectError::InvalidData(
            "Conflicting spline and path properties".into(),
        ));
    }
    let path = animation::convert(owner, duration)?;
    owner.entry("size".into()).or_insert_with(|| {
        vec![
            legacy::SIZE
                .map(|n| Scalar::Constant(ScalarValue::F32(n)))
                .to_vec(),
        ]
    });
    owner.insert("path".into(), vec![vec![path]]);
    Ok(())
}

/// Creation defaults store plain scalar values in the same element layout.
pub fn migrate_spline_defaults(
    values: &mut BTreeMap<String, Vec<Vec<ScalarValue>>>,
) -> Result<(), ProjectError> {
    let mut owner = StoredOwner::new();
    for id in ["points", "tension", "closed", "fill_enabled"] {
        if let Some(elements) = values.remove(id) {
            let rows = elements
                .into_iter()
                .map(|row| row.into_iter().map(Scalar::Constant).collect())
                .collect();
            owner.insert(id.to_owned(), rows);
        }
    }
    convert(&mut owner, Frame::ONE)?;
    for (id, elements) in owner {
        values.entry(id).or_insert_with(|| {
            elements
                .into_iter()
                .map(|row| row.into_iter().map(|v| v.initial_value().clone()).collect())
                .collect()
        });
    }
    Ok(())
}

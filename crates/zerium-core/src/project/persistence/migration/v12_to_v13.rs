//! Freeze older capture-range animation at its first authored key.
use serde::Deserialize;
use serde_json::Value;

use crate::{
    plugin::{PluginRegistry, TextureInput},
    project::{
        EffectInstanceId, ItemId, Scalar, TimelineItemKind,
        persistence::{
            ProjectError,
            items::{ProjectEffect, ProjectItemKind},
            migration::{Migration, entries, invalid_format},
            properties::{StoredOwner, StoredProperties, invalid},
        },
    },
    property::PropertySchema,
    time::Frame,
};

pub(super) fn migrate(migration: &mut Migration<'_>) -> Result<(), ProjectError> {
    let file = &mut migration.file;
    let plugins = migration.plugins;
    for scene in entries(file.get_mut("scenes"), "scenes")? {
        items(scene.get_mut("items"), plugins)?;
    }
    Ok(())
}

#[derive(Deserialize)]
struct CaptureItem {
    id: ItemId,
    duration: Frame,
    kind: ProjectItemKind,
    effects: Vec<ProjectEffect>,
    #[serde(deserialize_with = "StoredProperties::deserialize_object")]
    properties: StoredProperties,
}

pub(super) fn items(
    items: Option<&mut Value>,
    plugins: &PluginRegistry,
) -> Result<(), ProjectError> {
    for item in entries(items, "items")? {
        let fields = item
            .as_object_mut()
            .ok_or_else(|| ProjectError::InvalidData("Invalid legacy item".into()))?;
        let CaptureItem {
            id,
            duration,
            kind,
            effects,
            mut properties,
        } = CaptureItem::deserialize(&*fields).map_err(invalid_format)?;
        let mut changed = false;
        // Retired spline owners have no render-result inputs.
        if !super::v14_to_v15::is_spline_item(&kind)
            && let TimelineItemKind::Plugin { schema, .. } = kind.resolve(plugins)?
        {
            changed |= freeze_offsets(
                id,
                None,
                duration,
                &mut properties.item,
                schema.inputs(),
                schema.properties(),
            )?;
        }
        for effect in effects {
            if super::v14_to_v15::is_spline_effect(&effect) {
                continue;
            }
            let schema = effect.resolve(plugins)?;
            if let Some(owner) = properties.effects.get_mut(&effect.id()) {
                changed |= freeze_offsets(
                    id,
                    Some(effect.id()),
                    duration,
                    owner,
                    schema.inputs(),
                    schema.properties(),
                )?;
            }
        }
        if changed {
            fields.insert(
                "properties".into(),
                serde_json::to_value(properties).map_err(invalid_format)?,
            );
        }
    }
    Ok(())
}

fn freeze_offsets(
    item: ItemId,
    effect: Option<EffectInstanceId>,
    duration: Frame,
    values: &mut StoredOwner,
    inputs: &[TextureInput],
    schemas: &[PropertySchema],
) -> Result<bool, ProjectError> {
    let mut changed = false;
    for input in inputs {
        let TextureInput::RenderResult {
            start_offset,
            end_offset,
            ..
        } = input
        else {
            continue;
        };
        for id in [start_offset, end_offset] {
            let Some(elements) = values.get_mut(id) else {
                continue;
            };
            let [element] = elements.as_mut_slice() else {
                continue;
            };
            let [scalar] = element.as_mut_slice() else {
                continue;
            };
            let Scalar::Animated(track) = scalar else {
                continue;
            };
            let contract = schemas
                .iter()
                .find(|schema| schema.id() == id)
                .and_then(PropertySchema::single_scalar)
                .expect("validated render-result offset");
            if !track.is_valid_for(contract, duration) {
                return Err(invalid(item, effect, id));
            }
            *scalar = Scalar::Constant(track.stops()[0].value().clone());
            changed = true;
        }
    }
    Ok(changed)
}

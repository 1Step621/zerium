//! Convert coordinate rows to the current property groups before loading.
use std::collections::{HashMap, hash_map::Entry};

use serde::Deserialize;
use serde_json::Value;

use crate::{
    plugin::PluginRegistry,
    project::{
        EffectInstanceId, ItemId, Scalar, SceneId,
        persistence::{
            ProjectError,
            items::{ProjectEffect, ProjectItemKind, body_schemas},
            migration::{Migration, element_defaults, entries, invalid_format},
            properties::{StoredProperties, invalid, property_error, unknown},
        },
    },
    property::{PropertyCoord, PropertySchema},
};

#[derive(Clone, Copy)]
pub(super) enum RowPolicy {
    RepairGaps,
    Complete,
}

pub(super) fn migrate(migration: &mut Migration<'_>) -> Result<(), ProjectError> {
    let file = &mut migration.file;
    let plugins = migration.plugins;
    let policy = if migration.version == 10 {
        RowPolicy::RepairGaps
    } else {
        RowPolicy::Complete
    };
    let scenes = entries(file.get_mut("scenes"), "scenes")?;
    let mut arguments = HashMap::new();
    for scene in scenes.iter_mut() {
        let id = SceneId::deserialize(&scene["id"]).map_err(invalid_format)?;
        let mut schemas = Vec::new();
        for variable in entries(scene.get_mut("variables"), "scene variables")? {
            let source = variable
                .get_mut("source")
                .ok_or_else(|| ProjectError::InvalidData("Missing scene variable source".into()))?;
            if source["kind"].as_str() == Some("argument") {
                schemas.push(argument_schema(source)?);
            }
        }
        if arguments.insert(id, schemas).is_some() {
            return Err(ProjectError::InvalidData(format!(
                "Scene ID {id} is duplicated"
            )));
        }
    }
    for scene in scenes {
        items(scene.get_mut("items"), plugins, &arguments, policy)?;
    }
    Ok(())
}

pub(super) fn argument_schema(source: &mut Value) -> Result<PropertySchema, ProjectError> {
    super::v13_to_v14::normalize_editor(&mut source["schema"])?;
    let schema = source
        .get_mut("schema")
        .and_then(Value::as_object_mut)
        .ok_or_else(|| ProjectError::InvalidData("Invalid scene argument schema".into()))?;
    // Older files could disable connections on an instance argument.
    if schema.get("scene_bindable") == Some(&Value::Bool(false)) {
        schema.remove("scene_bindable");
    }
    PropertySchema::deserialize(&source["schema"]).map_err(invalid_format)
}

pub(super) fn items(
    items: Option<&mut Value>,
    plugins: &PluginRegistry,
    arguments: &HashMap<SceneId, Vec<PropertySchema>>,
    policy: RowPolicy,
) -> Result<(), ProjectError> {
    for item in entries(items, "items")? {
        if !item.is_object() {
            return Err(ProjectError::InvalidData("Invalid legacy item".into()));
        }
        let RowItem {
            id,
            kind,
            effects,
            properties,
        } = RowItem::deserialize(&*item).map_err(invalid_format)?;
        let body = if super::v14_to_v15::is_spline_item(&kind) {
            super::v14_to_v15::legacy_item(plugins)?
        } else {
            body_schemas(&kind.resolve(plugins)?, arguments)?.to_vec()
        };
        let mut owners = vec![(None, body)];
        for effect in effects {
            let properties = if super::v14_to_v15::is_spline_effect(&effect) {
                super::v14_to_v15::legacy_effect(plugins)?
            } else {
                effect.resolve(plugins)?.properties().to_vec()
            };
            owners.push((Some(effect.id()), properties));
        }
        let schemas = owners
            .iter()
            .flat_map(|(effect, schemas)| {
                schemas
                    .iter()
                    .map(move |schema| ((*effect, schema.id()), schema))
            })
            .collect();
        let branches = group_rows(id, properties, &schemas, policy)?;
        item["properties"] = serde_json::to_value(branches).map_err(invalid_format)?;
    }
    Ok(())
}

#[derive(Deserialize)]
struct RowItem {
    id: ItemId,
    kind: ProjectItemKind,
    effects: Vec<ProjectEffect>,
    properties: Vec<LegacyRow>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum LegacyRow {
    Scalar(LegacyScalar),
    Empty(LegacyEmpty),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LegacyScalar {
    effect_id: Option<EffectInstanceId>,
    path: LegacyPath,
    // Serde's untagged buffering cannot decode the i128 frames in a track.
    scalar: Value,
}

/// Explicitly empty arrays in the earlier row format.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LegacyEmpty {
    effect_id: Option<EffectInstanceId>,
    empty_array: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LegacyPath {
    property_id: String,
    coord: LegacyCoord,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct LegacyCoord {
    pub(super) element_index: Option<usize>,
    pub(super) tuple_index: Option<usize>,
}

impl LegacyCoord {
    pub(super) fn resolve(self, schema: &PropertySchema) -> Option<PropertyCoord> {
        if self.tuple_index.is_some() != schema.is_tuple()
            || self.element_index.is_some() != schema.array_bounds().is_some()
        {
            return None;
        }
        let coord = PropertyCoord::new(
            self.element_index.unwrap_or(0),
            self.tuple_index.unwrap_or(0),
        );
        schema.scalar(coord)?;
        Some(coord)
    }
}

fn group_rows(
    item: ItemId,
    rows: Vec<LegacyRow>,
    schemas: &HashMap<(Option<EffectInstanceId>, &str), &PropertySchema>,
    policy: RowPolicy,
) -> Result<StoredProperties, ProjectError> {
    let mut grouped = HashMap::<_, Vec<_>>::new();
    for row in rows {
        match row {
            LegacyRow::Scalar(LegacyScalar {
                effect_id,
                path,
                scalar,
            }) => {
                let scalar = Scalar::deserialize(scalar).map_err(invalid_format)?;
                let id = path.property_id;
                let schema = schemas
                    .get(&(effect_id, id.as_str()))
                    .ok_or_else(|| unknown(item, effect_id, &id))?;
                let coord = path
                    .coord
                    .resolve(schema)
                    .ok_or_else(|| invalid(item, effect_id, &id))?;
                if coord.element_index >= schema.array_bounds().map_or(1, |bounds| *bounds.end()) {
                    return Err(invalid(item, effect_id, &id));
                }
                match grouped.entry((effect_id, schema.id())) {
                    Entry::Occupied(mut entry) if !entry.get().is_empty() => {
                        entry.get_mut().push((coord, scalar));
                    }
                    Entry::Occupied(_) => return Err(invalid(item, effect_id, &id)),
                    Entry::Vacant(entry) => {
                        entry.insert(vec![(coord, scalar)]);
                    }
                }
            }
            LegacyRow::Empty(LegacyEmpty {
                effect_id,
                empty_array,
            }) => {
                if matches!(policy, RowPolicy::Complete) {
                    return Err(invalid(item, effect_id, &empty_array));
                }
                let schema = schemas
                    .get(&(effect_id, empty_array.as_str()))
                    .ok_or_else(|| unknown(item, effect_id, &empty_array))?;
                if schema.array_bounds().is_none()
                    || grouped
                        .insert((effect_id, schema.id()), Vec::new())
                        .is_some()
                {
                    return Err(invalid(item, effect_id, &empty_array));
                }
            }
        }
    }

    let mut stored = StoredProperties::default();
    for ((effect, id), mut rows) in grouped {
        let schema = schemas[&(effect, id)];
        let invalid = || invalid(item, effect, id);
        rows.sort_unstable_by_key(|(coord, _)| *coord);
        let count = rows.last().map_or(0, |(coord, _)| coord.element_index + 1);
        schema
            .validate_count(count)
            .map_err(|source| property_error(item, effect, source))?;
        let width = schema.components().len();
        let repair = matches!(policy, RowPolicy::RepairGaps) && rows.len() < count * width;
        if !repair && rows.len() != count * width {
            return Err(invalid());
        }
        let mut rows = rows.into_iter().peekable();
        let mut elements = Vec::with_capacity(count);
        for element in 0..count {
            let mut values = Vec::with_capacity(width);
            for (component, default) in element_defaults(schema, element).into_iter().enumerate() {
                let coord = PropertyCoord::new(element, component);
                match rows.peek() {
                    Some((next, _)) if *next == coord => values.push(rows.next().unwrap().1),
                    next if repair && next.is_none_or(|(next, _)| *next > coord) => {
                        values.push(Scalar::Constant(default));
                    }
                    _ => return Err(invalid()),
                }
            }
            elements.push(values);
        }
        if rows.next().is_some() {
            return Err(invalid());
        }
        let owner = match effect {
            Some(id) => stored.effects.entry(id).or_default(),
            None => &mut stored.item,
        };
        owner.insert(id.to_owned(), elements);
    }
    Ok(stored)
}

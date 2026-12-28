//! Convert ordinal IDs and owner-local values from legacy projects and scenes.

use std::collections::HashMap;

use serde::Deserialize;
use serde_json::{Map, Value};
use uuid::Uuid;

use crate::{
    plugin::{ItemSchema, PluginRegistry},
    project::{
        EffectInstanceId, ItemId, Scalar,
        animation::ScalarTrack,
        persistence::{
            DocumentKind, ProjectError,
            migration::{
                Migration, element_defaults, invalid_format,
                rows_to_v12::{LegacyCoord, argument_schema},
            },
            properties::{StoredOwner, StoredProperties, property_error},
        },
    },
    property::{PropertyCoord, PropertyError, PropertySchema, ScalarValue},
    time::{Frame, FrameRate, Time},
};

pub(super) fn migrate(migration: &mut Migration<'_>) -> Result<(), ProjectError> {
    let file = &mut migration.file;
    let project_id = migrate_project_ids(file, migration.kind)?;
    let playback_rate = frame_rate(file)?;
    let scenes = entries(file.get_mut("scenes"), "scenes")?;
    let legacy = LegacyDocument {
        project_id,
        playback_rate,
        plugins: migration.plugins,
        scene_arguments: migrate_scene_arguments(scenes, project_id)?,
    };
    for scene in scenes {
        legacy.migrate_scene(scene)?;
    }
    Ok(())
}

type Bindings = HashMap<(Uuid, Option<Uuid>), Vec<(String, LegacyPath)>>;

struct LegacyDocument<'a> {
    project_id: Uuid,
    playback_rate: FrameRate,
    plugins: &'a PluginRegistry,
    scene_arguments: HashMap<Uuid, Vec<PropertySchema>>,
}

impl LegacyDocument<'_> {
    fn migrate_scene(&self, scene: &mut Value) -> Result<(), ProjectError> {
        let scene = object_mut(scene, "scene")?;
        scene
            .entry("hidden_layers")
            .or_insert_with(|| Value::Array(Vec::new()));
        let scene_id = scene_uuid(self.project_id, scene.get("id"))?;
        scene.insert("id".into(), Value::String(scene_id.to_string()));
        let mut bindings = Bindings::new();
        for variable in entries(scene.get_mut("variables"), "scene variables")? {
            let variable = object_mut(variable, "scene variable")?;
            let Some(mut targets) = variable.remove("bindings") else {
                continue;
            };
            let source = variable
                .get("source")
                .ok_or_else(|| invalid("Missing scene variable source"))?;
            let variable_id = match source["kind"].as_str() {
                Some("argument") => string(&source["schema"], "id")?.to_owned(),
                Some("calculation") => string(source, "id")?.to_owned(),
                _ => return Err(invalid("Invalid scene variable source")),
            };
            let targets = targets
                .as_array_mut()
                .ok_or_else(|| invalid("Invalid scene connections"))?;
            for binding in targets {
                let (owner, path) = migrate_binding(binding, self.project_id, scene_id)?;
                bindings
                    .entry(owner)
                    .or_default()
                    .push((variable_id.clone(), path));
            }
        }
        for item in entries(scene.get_mut("items"), "scene items")? {
            self.migrate_item(item, scene_id, &mut bindings)?;
        }
        if !bindings.is_empty() {
            return Err(invalid(
                "A scene connection refers to a missing item or effect",
            ));
        }
        Ok(())
    }

    fn migrate_item(
        &self,
        item: &mut Value,
        scene_id: Uuid,
        bindings: &mut Bindings,
    ) -> Result<(), ProjectError> {
        let item = object_mut(item, "scene item")?;
        let id = item_uuid(scene_id, ordinal(item.get("id"))?)?;
        item.insert("id".into(), Value::String(id.to_string()));
        let kind = item
            .get_mut("kind")
            .ok_or_else(|| invalid("Missing item kind"))?;
        let legacy;
        let (schema, scene_schemas) = match kind["type"].as_str() {
            Some("plugin")
                if super::v14_to_v15::spline_item(
                    string(kind, "plugin_id")?,
                    string(kind, "item_id")?,
                ) =>
            {
                legacy = super::v14_to_v15::legacy_item(self.plugins)?;
                (None, Some(legacy.as_slice()))
            }
            Some("plugin") => {
                let plugin_id = string(kind, "plugin_id")?;
                let item_id = string(kind, "item_id")?;
                let schema = self
                    .plugins
                    .item(plugin_id, item_id)
                    .ok_or_else(|| invalid("Item plugin not found"))?;
                if schema.playback().is_some() {
                    let property = source_duration_property(plugin_id, item_id)?;
                    migrate_playback(item, &schema, property, self.playback_rate)?;
                }
                (Some(schema), None)
            }
            Some("scene") => {
                let kind = object_mut(kind, "scene reference")?;
                let project = take_legacy_project_id(kind)?;
                let scene = scene_uuid(project, kind.get("scene_id"))?;
                kind.insert("scene_id".into(), Value::String(scene.to_string()));
                let schemas = self
                    .scene_arguments
                    .get(&scene)
                    .ok_or_else(|| invalid("Scene not found"))?;
                (None, Some(schemas.as_slice()))
            }
            _ => return Err(invalid("Invalid item kind")),
        };
        let schemas = match &schema {
            Some(schema) => schema.properties(),
            None => scene_schemas.expect("scene item schemas"),
        };
        let mut properties = StoredProperties {
            item: migrate_owner(item, id, None, schemas, bindings)?,
            ..StoredProperties::default()
        };
        for effect in entries(item.get_mut("effects"), "effects")? {
            let effect_id = effect_uuid(self.project_id, ordinal(effect.get("id"))?)?;
            let plugin = string(effect, "plugin_id")?;
            let entry = string(effect, "effect_id")?;
            let schema;
            let legacy;
            let properties_schema = if super::v14_to_v15::spline_effect(plugin, entry) {
                legacy = super::v14_to_v15::legacy_effect(self.plugins)?;
                legacy.as_slice()
            } else {
                schema = self
                    .plugins
                    .effect(plugin, entry)
                    .ok_or_else(|| invalid("Effect plugin not found"))?;
                schema.properties()
            };
            let effect = object_mut(effect, "effect")?;
            effect.insert("id".into(), Value::String(effect_id.to_string()));
            let values = migrate_owner(effect, id, Some(effect_id), properties_schema, bindings)?;
            if !values.is_empty() {
                properties
                    .effects
                    .insert(EffectInstanceId::from_uuid(effect_id), values);
            }
        }
        item.insert(
            "properties".into(),
            serde_json::to_value(properties).map_err(invalid_format)?,
        );
        Ok(())
    }
}

fn migrate_owner(
    owner: &mut Map<String, Value>,
    item_id: Uuid,
    effect_id: Option<Uuid>,
    schemas: &[PropertySchema],
    bindings: &mut Bindings,
) -> Result<StoredOwner, ProjectError> {
    owner.entry("hidden").or_insert(Value::Bool(false));
    owner.remove("aspect_ratio");
    for animation in entries(owner.get_mut("animations"), "animations")? {
        migrate_track(animation)?;
    }

    let values = owner
        .remove("properties")
        .unwrap_or_else(|| Value::Object(Map::new()));
    let values: Map<String, Value> = deserialize(values, "Invalid properties")?;

    let item = ItemId::from_uuid(item_id);
    let effect = effect_id.map(EffectInstanceId::from_uuid);
    let mut stored = StoredOwner::new();
    let mut element_indices = HashMap::<String, HashMap<u64, usize>>::new();
    let schemas_by_id: HashMap<_, _> = schemas.iter().map(|schema| (schema.id(), schema)).collect();
    for (property_id, mut value) in values {
        let schema = schemas_by_id
            .get(property_id.as_str())
            .copied()
            .ok_or_else(|| {
                property_error(
                    item,
                    effect,
                    PropertyError::UnknownProperty {
                        property_id: property_id.clone(),
                    },
                )
            })?;
        if value.get("array").is_some() {
            if value.as_object().is_none_or(|object| object.len() != 1) {
                return Err(invalid("Invalid array value"));
            }
            let mut array = value["array"].take();
            if array.is_array() {
                array = Value::Object(Map::from_iter([("elements".into(), array)]));
            }
            let array: OwnerArray = deserialize(array, "Invalid property array")?;
            let bounds = schema.array_bounds().ok_or_else(|| {
                property_error(
                    item,
                    effect,
                    PropertyError::InvalidValue {
                        property_id: property_id.clone(),
                    },
                )
            })?;
            let mut indices = HashMap::new();
            let mut elements = Vec::with_capacity(array.elements.len());
            for (index, element) in array.elements.into_iter().enumerate() {
                if element.id == 0 || indices.insert(element.id, index).is_some() {
                    return Err(invalid("Invalid or duplicate array element ID"));
                }
                elements.push(read_components(schema, Some(index), element.value)?);
            }
            // Some required arrays were stored empty. Keep their defaults without
            // giving dangling references IDs that the file never contained.
            if !elements.is_empty() || *bounds.start() == 0 {
                stored.insert(property_id.clone(), elements);
            }
            element_indices.insert(property_id, indices);
        } else {
            stored.insert(property_id, vec![read_components(schema, None, value)?]);
        }
    }

    for schema in schemas {
        if stored.contains_key(schema.id()) {
            continue;
        }
        let count = schema.initial_array().map_or(1, <[_]>::len);
        if count == 0 {
            continue;
        }
        if schema.array_bounds().is_some() {
            // References to omitted arrays used the ordinal IDs of their defaults.
            element_indices
                .entry(schema.id().to_owned())
                .or_insert_with(|| (0..count).map(|index| (index as u64 + 1, index)).collect());
        }
        let elements = (0..count)
            .map(|index| {
                element_defaults(schema, index)
                    .into_iter()
                    .map(Scalar::Constant)
                    .collect()
            })
            .collect();
        stored.insert(schema.id().to_owned(), elements);
    }

    let position = |path: LegacyPath| {
        let element_index = match path.element_id {
            Some(id) => Some(
                *element_indices
                    .get(&path.property)
                    .and_then(|indices| indices.get(&id))
                    .ok_or_else(|| {
                        invalid("A property reference points to a missing array element")
                    })?,
            ),
            None => None,
        };
        let schema = schemas_by_id
            .get(path.property.as_str())
            .ok_or_else(|| invalid("A property reference points to an unknown property"))?;
        let coord = LegacyCoord {
            element_index,
            tuple_index: path.scalar_index,
        }
        .resolve(schema)
        .ok_or_else(|| invalid("A property reference points to an invalid scalar component"))?;
        Ok::<_, ProjectError>((schema.id(), coord))
    };
    let tracks = deserialize::<Vec<OwnerTrack>>(
        owner
            .remove("animations")
            .expect("animations checked above"),
        "Invalid property tracks",
    )?;
    for OwnerTrack { path, track } in tracks {
        let (id, coord) = position(path)?;
        let Some(scalar @ Scalar::Constant(_)) = component_at(&mut stored, id, coord) else {
            return Err(invalid(
                "An animation points to a missing or already animated property component",
            ));
        };
        *scalar = Scalar::Animated(track);
    }
    for (variable_id, path) in bindings.remove(&(item_id, effect_id)).unwrap_or_default() {
        let (id, coord) = position(path)?;
        let Some(scalar @ Scalar::Constant(_)) = component_at(&mut stored, id, coord) else {
            return Err(invalid(
                "A scene connection points to an invalid property component",
            ));
        };
        *scalar = Scalar::Bound {
            variable_id,
            fallback: scalar.initial_value().clone(),
        };
    }

    // Repair incomplete tuples only after resolving the legacy references.
    for (id, elements) in &mut stored {
        let schema = schemas_by_id[id.as_str()];
        schema
            .validate_count(elements.len())
            .map_err(|source| property_error(item, effect, source))?;
        for (index, element) in elements.iter_mut().enumerate() {
            let missing = element_defaults(schema, index)
                .into_iter()
                .skip(element.len())
                .map(Scalar::Constant);
            element.extend(missing);
        }
    }
    Ok(stored)
}

fn component_at<'a>(
    stored: &'a mut StoredOwner,
    id: &str,
    coord: PropertyCoord,
) -> Option<&'a mut Scalar> {
    stored
        .get_mut(id)?
        .get_mut(coord.element_index)?
        .get_mut(coord.component_index)
}

fn migrate_project_ids(
    file: &mut Map<String, Value>,
    kind: DocumentKind,
) -> Result<Uuid, ProjectError> {
    let project = take_legacy_project_id(file)?;
    let root = match kind {
        DocumentKind::Project => {
            file.insert("project_id".into(), Value::String(project.to_string()));
            "main_scene"
        }
        DocumentKind::Scene => "root_scene",
    };
    let scene = scene_uuid(project, file.get(root))?;
    file.insert(root.into(), Value::String(scene.to_string()));
    Ok(project)
}

fn take_legacy_project_id(fields: &mut Map<String, Value>) -> Result<Uuid, ProjectError> {
    if fields.contains_key("project_id") {
        return Err(invalid("Unexpected project_id in legacy data"));
    }
    let high = fields
        .remove("project_high")
        .and_then(|value| value.as_u64())
        .ok_or_else(|| invalid("Invalid project_high"))?;
    let low = fields
        .remove("project_low")
        .and_then(|value| value.as_u64())
        .ok_or_else(|| invalid("Invalid project_low"))?;
    let project = Uuid::from_u128((u128::from(high) << 64) | u128::from(low));
    if project.is_nil() {
        return Err(invalid("Invalid legacy project ID"));
    }
    Ok(project)
}

// Preserve references across independently opened copies of the same legacy document.
fn scene_uuid(project: Uuid, value: Option<&Value>) -> Result<Uuid, ProjectError> {
    let id = ordinal(value)?;
    if id == u64::MAX {
        return Err(invalid("Invalid legacy ID"));
    }
    Ok(Uuid::new_v5(&project, format!("scene:{id}").as_bytes()))
}

fn item_uuid(scene: Uuid, id: u64) -> Result<Uuid, ProjectError> {
    let id = positive_ordinal(id)?;
    Ok(Uuid::new_v5(&scene, format!("item:{id}").as_bytes()))
}

fn effect_uuid(project: Uuid, id: u64) -> Result<Uuid, ProjectError> {
    let id = positive_ordinal(id)?;
    Ok(Uuid::new_v5(&project, format!("effect:{id}").as_bytes()))
}

fn ordinal(value: Option<&Value>) -> Result<u64, ProjectError> {
    value
        .and_then(Value::as_u64)
        .ok_or_else(|| invalid("Invalid legacy ID"))
}

fn positive_ordinal(id: u64) -> Result<u64, ProjectError> {
    if id == 0 || id == u64::MAX {
        return Err(invalid("Invalid legacy ID"));
    }
    Ok(id)
}

fn entries<'a>(value: Option<&'a mut Value>, name: &str) -> Result<&'a mut [Value], ProjectError> {
    value
        .and_then(Value::as_array_mut)
        .map(Vec::as_mut_slice)
        .ok_or_else(|| invalid(format!("Invalid {name}")))
}

fn object_mut<'a>(
    value: &'a mut Value,
    name: &str,
) -> Result<&'a mut Map<String, Value>, ProjectError> {
    value
        .as_object_mut()
        .ok_or_else(|| invalid(format!("Invalid {name}")))
}

fn string<'a>(value: &'a Value, field: &str) -> Result<&'a str, ProjectError> {
    value
        .get(field)
        .and_then(Value::as_str)
        .ok_or_else(|| invalid(format!("Invalid {field}")))
}

fn invalid(message: impl Into<String>) -> ProjectError {
    ProjectError::InvalidData(message.into())
}

fn migrate_track(animation: &mut Value) -> Result<(), ProjectError> {
    let track = animation
        .get_mut("track")
        .ok_or_else(|| invalid("Missing animation track"))?;
    let track = object_mut(track, "animation track")?;
    let span = track
        .remove("span_frames")
        .and_then(|span| span.as_u64())
        .filter(|span| *span > 0)
        .ok_or_else(|| invalid("Invalid animation span"))?;
    let Some(Value::Array(interpolations)) = track.remove("interpolations") else {
        return Err(invalid("Invalid animation interpolations"));
    };
    let stops = entries(track.get_mut("stops"), "animation stops")?;
    let end = stops
        .last()
        .and_then(|stop| stop.get("frame"))
        .and_then(Value::as_u64);
    if end != Some(span) {
        return Err(invalid("Animation span does not match its endpoint"));
    }
    if stops.len() < 2 || interpolations.len() + 1 != stops.len() {
        return Err(invalid("Animation keys and interpolations do not match"));
    }
    // The final key's outgoing interpolation is unused.
    let interpolations = interpolations
        .into_iter()
        .chain([Value::String("linear".into())]);
    for (stop, interpolation) in stops.iter_mut().zip(interpolations) {
        let stop = object_mut(stop, "animation stop")?;
        if stop.contains_key("interpolation") {
            return Err(invalid("Unexpected interpolation in legacy key"));
        }
        stop.insert("interpolation".into(), interpolation);
    }
    Ok(())
}

fn migrate_playback(
    item: &mut Map<String, Value>,
    schema: &ItemSchema,
    source_duration_property: &str,
    rate: FrameRate,
) -> Result<(), ProjectError> {
    if item.get("duration").is_none_or(Value::is_null) {
        let duration = duration(item, schema, source_duration_property, rate)?;
        item.insert("duration".into(), Value::from(duration.get() as u64));
    }
    if let (None, Some(properties)) = (
        schema.property(source_duration_property),
        item.get_mut("properties").and_then(Value::as_object_mut),
    ) {
        properties.remove(source_duration_property);
    }
    Ok(())
}

pub(super) fn frame_rate(file: &Map<String, Value>) -> Result<FrameRate, ProjectError> {
    let rate: [u32; 2] = serde_json::from_value(
        file.get("frame_rate")
            .cloned()
            .ok_or_else(|| invalid("Missing frame rate"))?,
    )
    .map_err(|source| ProjectError::InvalidFormat {
        message: "Invalid frame rate".into(),
        source,
    })?;
    FrameRate::new(rate[0], rate[1]).ok_or_else(|| invalid("Invalid frame rate"))
}

/// The old bundled playback items shared this property ID and a five-second default.
pub(super) fn source_duration_property(
    plugin: &str,
    item: &str,
) -> Result<&'static str, ProjectError> {
    match (plugin, item) {
        ("zerium.builtin", "video" | "image_sequence" | "audio") => Ok("source_duration"),
        _ => Err(invalid(format!(
            "Automatic migration of legacy playback is unsupported for '{plugin}:{item}'"
        ))),
    }
}

pub(super) fn duration(
    item: &Map<String, Value>,
    schema: &ItemSchema,
    source_duration_property: &str,
    rate: FrameRate,
) -> Result<Frame, ProjectError> {
    let playback = schema
        .playback()
        .ok_or_else(|| invalid("Playback declaration not found"))?;
    let properties = item.get("properties").and_then(Value::as_object);
    let speed = f32_property(properties, &playback.playback_speed, 1.)?;
    if speed <= 0. {
        return Err(invalid("Invalid legacy playback speed"));
    }
    let span = f32_property(properties, source_duration_property, 5.)?;
    let span =
        Time::new(f64::from(span)).ok_or_else(|| invalid("Invalid legacy source duration"))?;
    duration_for_span(span, f64::from(speed), rate)
}

fn f32_property(
    properties: Option<&Map<String, Value>>,
    id: &str,
    default: f32,
) -> Result<f32, ProjectError> {
    let Some(value) = properties.and_then(|properties| properties.get(id)) else {
        return Ok(default);
    };
    value
        .as_object()
        .filter(|fields| fields.len() == 1)
        .and_then(|fields| fields.get("f32"))
        .and_then(Value::as_f64)
        .map(|value| value as f32)
        .filter(|value| value.is_finite())
        .ok_or_else(|| invalid(format!("Invalid legacy f32 property '{id}'")))
}

pub(super) fn duration_for_span(
    span: Time,
    speed: f64,
    rate: FrameRate,
) -> Result<Frame, ProjectError> {
    if span <= Time::ZERO {
        return Err(invalid("Invalid legacy source duration"));
    }
    let time = span / speed;
    let nearest = time.nearest_frame(rate);
    // Preserve the legacy f32 rounding at the frame conversion boundary.
    let frames = if (Time::new(nearest.get() as f64 / rate.fps()).expect("finite frame count")
        * speed)
        .get() as f32
        == span.get() as f32
    {
        nearest.get() as u64
    } else {
        time.frames(rate).ceil() as u64
    };
    Ok(Frame::new(frames).max(Frame::ONE))
}

fn migrate_scene_arguments(
    scenes: &mut [Value],
    project: Uuid,
) -> Result<HashMap<Uuid, Vec<PropertySchema>>, ProjectError> {
    let mut arguments = HashMap::new();
    for scene in scenes {
        let id = scene_uuid(project, scene.get("id"))?;
        let mut schemas = Vec::new();
        for variable in entries(scene.get_mut("variables"), "scene variables")? {
            let source = variable
                .get_mut("source")
                .ok_or_else(|| invalid("Missing scene variable source"))?;
            if source["kind"].as_str() != Some("argument") {
                continue;
            }
            if let Some(ui) = source
                .get_mut("schema")
                .and_then(|schema| schema.get_mut("ui"))
                .and_then(Value::as_object_mut)
            {
                ui.remove("visible");
            }
            if source["schema"]["type"].as_str() == Some("color")
                && let Some(limits) = source.get_mut("limits").and_then(Value::as_object_mut)
            {
                limits.remove("min");
                limits.remove("max");
            }
            schemas.push(argument_schema(source)?);
        }
        if arguments.insert(id, schemas).is_some() {
            return Err(invalid(format!("Scene ID {id} is duplicated")));
        }
    }
    Ok(arguments)
}

fn migrate_binding(
    binding: &mut Value,
    project: Uuid,
    scene: Uuid,
) -> Result<((Uuid, Option<Uuid>), LegacyPath), ProjectError> {
    let old: LegacyBinding = deserialize(binding.take(), "Invalid legacy scene binding")?;
    let item = item_uuid(scene, old.item_id)?;
    let effect = match old.owner {
        Owner::Item => None,
        Owner::Effect(id) => Some(effect_uuid(project, id)?),
    };
    if old.path.element_id == Some(0) {
        return Err(invalid("Invalid legacy array element ID"));
    }
    Ok(((item, effect), old.path))
}

fn deserialize<T: serde::de::DeserializeOwned>(
    value: Value,
    message: &str,
) -> Result<T, ProjectError> {
    serde_json::from_value(value).map_err(|source| ProjectError::InvalidFormat {
        message: message.into(),
        source,
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LegacyBinding {
    item_id: u64,
    owner: Owner,
    path: LegacyPath,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Owner {
    Item,
    Effect(u64),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LegacyPath {
    property: String,
    element_id: Option<u64>,
    scalar_index: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OwnerTrack {
    path: LegacyPath,
    track: ScalarTrack,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OwnerArray {
    elements: Vec<OwnerElement>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OwnerElement {
    id: u64,
    value: Value,
}

fn read_components(
    schema: &PropertySchema,
    element_index: Option<usize>,
    mut value: Value,
) -> Result<Vec<Scalar>, ProjectError> {
    let component = |tuple_index, value| {
        let scalar = deserialize::<ScalarValue>(value, "Invalid scalar property value")?;
        LegacyCoord {
            element_index,
            tuple_index,
        }
        .resolve(schema)
        .ok_or_else(|| invalid("Invalid property component"))?;
        Ok(Scalar::Constant(scalar))
    };
    if value.get("tuple").is_some() {
        if value.as_object().is_none_or(|object| object.len() != 1) {
            return Err(invalid("Invalid tuple value"));
        }
        let values: Vec<Value> = deserialize(value["tuple"].take(), "Invalid property tuple")?;
        if values.len() < 2 {
            return Err(invalid(
                "A property tuple must have at least two components",
            ));
        }
        values
            .into_iter()
            .enumerate()
            .map(|(index, value)| component(Some(index), value))
            .collect()
    } else {
        Ok(vec![component(None, value)?])
    }
}

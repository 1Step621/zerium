//! Version dispatch and migration of saved user preferences.

use std::io;

use super::{AppConfig, FORMAT_VERSION};
use serde::Deserialize;
use serde_json::{Map, Value};

#[derive(Deserialize)]
struct Header {
    #[serde(default)]
    format_version: u32,
}

pub(super) fn decode(bytes: &[u8]) -> io::Result<AppConfig> {
    let header: Header = serde_json::from_slice(bytes)?;
    match header.format_version {
        FORMAT_VERSION => Ok(serde_json::from_slice(bytes)?),
        version @ 0..=2 => {
            let mut file: Map<String, Value> = serde_json::from_slice(bytes)?;
            if version < 2 {
                migrate_defaults(&mut file, version);
            }
            let mut config: AppConfig = serde_json::from_value(Value::Object(file))?;
            config.creation_defaults.migrate_splines();
            config.format_version = FORMAT_VERSION;
            Ok(config)
        }
        version => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Unsupported configuration format (version {version})"),
        )),
    }
}

fn migrate_defaults(file: &mut Map<String, Value>, version: u32) {
    let Some(defaults) = file.get_mut("creation_defaults") else {
        return;
    };
    for group in ["items", "effects"] {
        let Some(plugins) = defaults.get_mut(group).and_then(Value::as_object_mut) else {
            continue;
        };
        let definitions = plugins
            .values_mut()
            .filter_map(Value::as_object_mut)
            .flat_map(Map::values_mut);
        for properties in definitions.filter_map(Value::as_object_mut) {
            properties.retain(|_, value| {
                let elements = if version == 0 && !value.is_array() {
                    legacy_elements(value)
                } else {
                    row_elements(value)
                };
                let Some(elements) = elements else {
                    return false;
                };
                *value = Value::Array(elements);
                true
            });
        }
    }
}

fn legacy_elements(value: &Value) -> Option<Vec<Value>> {
    if let Some(array) = value.get("array") {
        let elements = array.get("elements").unwrap_or(array).as_array()?;
        elements
            .iter()
            .map(|element| legacy_element(element.get("value").unwrap_or(element)))
            .collect()
    } else {
        Some(vec![legacy_element(value)?])
    }
}

fn legacy_element(value: &Value) -> Option<Value> {
    if let Some(tuple) = value.get("tuple") {
        (tuple.as_array()?.len() >= 2).then(|| tuple.clone())
    } else {
        Some(Value::Array(vec![value.clone()]))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LegacyRow {
    coord: LegacyCoord,
    value: Value,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LegacyCoord {
    element_index: Option<usize>,
    tuple_index: Option<usize>,
}

fn row_elements(value: &Value) -> Option<Vec<Value>> {
    let mut rows: Vec<LegacyRow> = serde_json::from_value(value.clone()).ok()?;
    rows.sort_unstable_by_key(|row| (row.coord.element_index, row.coord.tuple_index));
    let Some(first) = rows.first() else {
        return Some(Vec::new());
    };
    let array = first.coord.element_index.is_some();
    let tuple = first.coord.tuple_index.is_some();
    let mut elements: Vec<Vec<Value>> = Vec::new();
    for LegacyRow { coord, value } in rows {
        if coord.element_index.is_some() != array || coord.tuple_index.is_some() != tuple {
            return None;
        }
        let element = coord.element_index.unwrap_or(0);
        if element == elements.len() {
            elements.push(Vec::new());
        }
        let components = elements.get_mut(element)?;
        if coord.tuple_index.unwrap_or(0) != components.len() {
            return None;
        }
        components.push(value);
    }
    let width = elements.first()?.len();
    if (tuple && width < 2) || elements.iter().any(|element| element.len() != width) {
        return None;
    }
    Some(elements.into_iter().map(Value::Array).collect())
}

//! Convert old documents and clipboard data to the current representation.
mod ordinals_to_v12;
mod rows_to_v12;
mod v12_to_v13;
mod v13_to_v14;
mod v14_to_v15;
mod v1_to_v2;
mod v2_to_v5;
mod v4_to_v5;
mod v5_to_v6;
mod v6_to_v7;
mod v7_to_v8;
mod v8_to_v9;

pub use v14_to_v15::migrate_spline_defaults;

use std::collections::HashMap;

use serde::Deserialize;
use serde_json::{Map, Value};

use crate::{
    plugin::PluginRegistry,
    project::{
        SceneId,
        persistence::{
            CurrentJson, DocumentKind, FORMAT_VERSION, ProjectError,
            clipboard::{TIMELINE_CLIPBOARD_FORMAT, invalid_clipboard},
            invalid_format,
        },
    },
    property::{PropertySchema, ScalarValue},
};

pub(super) fn document<'a>(
    source: &'a str,
    plugins: &PluginRegistry,
) -> Result<(DocumentKind, CurrentJson<'a>), ProjectError> {
    let Header {
        kind,
        format_version,
    } = serde_json::from_str(source).map_err(invalid_format)?;
    if format_version == FORMAT_VERSION {
        return Ok((kind, CurrentJson::Text(source)));
    }
    let first_version = match kind {
        DocumentKind::Project => 1,
        DocumentKind::Scene => 10,
    };
    if !(first_version..FORMAT_VERSION).contains(&format_version) {
        return Err(unsupported_version(format_version));
    }

    let mut migration = Migration {
        kind,
        version: format_version,
        file: serde_json::from_str(source).map_err(invalid_format)?,
        plugins,
    };
    migration.file.remove("format_version");
    while migration.version != FORMAT_VERSION {
        let (next, migrate) = migration.next_step()?;
        migrate(&mut migration)?;
        migration.version = next;
    }
    migration
        .file
        .insert("format_version".into(), Value::from(FORMAT_VERSION));
    Ok((kind, CurrentJson::Value(Value::Object(migration.file))))
}

pub(super) fn clipboard<'a>(
    source: &'a str,
    plugins: &PluginRegistry,
    arguments: &HashMap<SceneId, Vec<PropertySchema>>,
) -> Result<CurrentJson<'a>, ProjectError> {
    #[derive(Deserialize)]
    struct Header {
        format: String,
    }

    let header: Header = serde_json::from_str(source).map_err(invalid_clipboard)?;
    let policy = match header.format.as_str() {
        TIMELINE_CLIPBOARD_FORMAT => return Ok(CurrentJson::Text(source)),
        "zerium/timeline-items/v11" | "zerium/timeline-items/v10" => None,
        "zerium/timeline-items/v9" => Some(rows_to_v12::RowPolicy::Complete),
        "zerium/timeline-items/v8" => Some(rows_to_v12::RowPolicy::RepairGaps),
        _ => {
            return Err(ProjectError::UnsupportedFormat(
                "Unsupported clipboard format".into(),
            ));
        }
    };
    let mut file: Map<String, Value> = serde_json::from_str(source).map_err(invalid_clipboard)?;
    if let Some(policy) = policy {
        rows_to_v12::items(file.get_mut("items"), plugins, arguments, policy)?;
    }
    if header.format != "zerium/timeline-items/v11" {
        v12_to_v13::items(file.get_mut("items"), plugins)?;
    }
    v14_to_v15::items(file.get_mut("items"))?;
    file.insert("format".into(), Value::from(TIMELINE_CLIPBOARD_FORMAT));
    Ok(CurrentJson::Value(Value::Object(file)))
}

fn element_defaults(schema: &PropertySchema, element: usize) -> Vec<ScalarValue> {
    if let Some(initial) = schema
        .initial_array()
        .and_then(|elements| elements.get(element))
    {
        return initial.clone();
    }
    schema
        .components()
        .iter()
        .map(|scalar| scalar.default_value())
        .collect()
}

fn entries<'a>(value: Option<&'a mut Value>, field: &str) -> Result<&'a mut [Value], ProjectError> {
    value
        .and_then(Value::as_array_mut)
        .map(Vec::as_mut_slice)
        .ok_or_else(|| ProjectError::InvalidData(format!("Invalid legacy {field}")))
}

struct Migration<'a> {
    kind: DocumentKind,
    version: u32,
    file: Map<String, Value>,
    plugins: &'a PluginRegistry,
}

type Step = fn(&mut Migration<'_>) -> Result<(), ProjectError>;

impl Migration<'_> {
    fn next_step(&self) -> Result<(u32, Step), ProjectError> {
        Ok(match self.version {
            1 => (2, v1_to_v2::migrate),
            // v2 only cleared the derived cache that v3 removes.
            2 | 3 => (5, v2_to_v5::migrate),
            4 => (5, v4_to_v5::migrate),
            5 => (6, v5_to_v6::migrate),
            6 => (7, v6_to_v7::migrate),
            7 => (8, v7_to_v8::migrate),
            8 => (9, v8_to_v9::migrate),
            // Both v10 layouts exist. The ordinal layout still splits the project ID.
            9 => (12, ordinals_to_v12::migrate),
            10 if self.file.contains_key("project_high") => (12, ordinals_to_v12::migrate),
            10 | 11 => (12, rows_to_v12::migrate),
            12 => (13, v12_to_v13::migrate),
            13 => (14, v13_to_v14::migrate),
            14 => (15, v14_to_v15::migrate),
            version => return Err(unsupported_version(version)),
        })
    }
}

fn unsupported_version(version: u32) -> ProjectError {
    ProjectError::UnsupportedFormat(format!("Unsupported file format (version {version})"))
}

#[derive(Deserialize)]
struct Header {
    // Project files omit the type marker; portable scenes declare it.
    #[serde(default, rename = "type")]
    kind: DocumentKind,
    format_version: u32,
}

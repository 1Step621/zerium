//! Convert old documents and clipboard data to the current representation.
mod v1;
mod v10;
mod v12;
mod v13;
mod v14;
mod v3;
mod v4;
mod v5;
mod v6;
mod v7;
mod v8;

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
    match (kind, format_version) {
        (_, FORMAT_VERSION) => return Ok((kind, CurrentJson::Text(source))),
        (DocumentKind::Project, 1..=13) | (DocumentKind::Scene, 10..=13) => {}
        (_, version) => {
            return Err(ProjectError::UnsupportedFormat(format!(
                "Unsupported file format (version {version})"
            )));
        }
    };
    let mut migration = Migration {
        format_version,
        file: serde_json::from_str(source).map_err(invalid_format)?,
        plugins,
    };
    // v1, v10 and v12 decode argument schemas while migrating other fields.
    v14::normalize_argument_editors(&mut migration.file)?;
    if format_version < 10 {
        migration.file.remove("format_version");
        if migration.format_version <= 1 {
            v1::migrate(&mut migration)?;
        }
        // v2's only step cleared the derived media cache, which v3 removes.
        if migration.format_version <= 3 {
            v3::migrate(&mut migration)?;
        }
        if migration.format_version <= 4 {
            v4::migrate(&mut migration)?;
        }
        if migration.format_version <= 5 {
            v5::migrate(&mut migration)?;
        }
        if migration.format_version <= 6 {
            v6::migrate(&mut migration)?;
        }
        if migration.format_version <= 7 {
            v7::migrate(&mut migration)?;
        }
        if migration.format_version <= 8 {
            v8::migrate(&mut migration)?;
        }
        v10::migrate(&mut migration)?;
    } else if format_version < 12 {
        let policy = if format_version == 11 {
            v12::RowPolicy::Complete
        } else {
            v12::RowPolicy::RepairGaps
        };
        v12::document(&mut migration.file, plugins, policy)?;
    }
    if format_version < 13 {
        v13::document(&mut migration.file, plugins)?;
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
        "zerium/timeline-items/v10" => None,
        "zerium/timeline-items/v9" => Some(v12::RowPolicy::Complete),
        "zerium/timeline-items/v8" => Some(v12::RowPolicy::RepairGaps),
        _ => {
            return Err(ProjectError::UnsupportedFormat(
                "Unsupported clipboard format".into(),
            ));
        }
    };
    let mut file: Map<String, Value> = serde_json::from_str(source).map_err(invalid_clipboard)?;
    if let Some(policy) = policy {
        v12::items(file.get_mut("items"), plugins, arguments, policy)?;
    }
    v13::items(file.get_mut("items"), plugins)?;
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

/// Migration state; the version advances with the document, including steps that
/// skip an intermediate format. Serialize it back into the file only at the end.
struct Migration<'a> {
    format_version: u32,
    file: Map<String, Value>,
    plugins: &'a PluginRegistry,
}

#[derive(Deserialize)]
struct Header {
    // Project files omit the type marker; portable scenes declare it.
    #[serde(default, rename = "type")]
    kind: DocumentKind,
    format_version: u32,
}

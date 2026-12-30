//! Convert old project and scene files to the current representation.
mod ordinals_to_v12;
mod rows_to_v12;
mod v12_to_v13;
mod v13_to_v14;
mod v14_to_v15;
mod v15_to_v16;
mod v1_to_v2;
mod v2_to_v5;
mod v4_to_v5;
mod v5_to_v6;
mod v6_to_v7;
mod v7_to_v8;
mod v8_to_v9;

pub use v14_to_v15::migrate_spline_defaults;

use serde::Deserialize;
use serde_json::{Map, Value};

use crate::{
    plugin::PluginRegistry,
    project::persistence::{
        CurrentJson, DocumentKind, FORMAT_VERSION, ProjectError, invalid_format,
    },
    property::{PropertySchema, ScalarValue},
    time::FrameRate,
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

fn frame_rate(file: &Map<String, Value>) -> Result<FrameRate, ProjectError> {
    let [numerator, denominator] = <[u32; 2]>::deserialize(
        file.get("frame_rate")
            .ok_or_else(|| ProjectError::InvalidData("Missing frame rate".into()))?,
    )
    .map_err(invalid_format)?;
    FrameRate::new(numerator, denominator)
        .ok_or_else(|| ProjectError::InvalidData("Invalid frame rate".into()))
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
            15 => (16, v15_to_v16::migrate),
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

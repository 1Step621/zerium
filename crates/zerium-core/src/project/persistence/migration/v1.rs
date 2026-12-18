//! Version 1 → 2: normalize scene arguments into scene variables.
use serde::Deserialize;
use serde_json::Value;

use crate::{
    project::{
        SceneVariable,
        persistence::{ProjectError, invalid_format, migration::Migration},
    },
    property::PropertySchema,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Argument {
    schema: Value,
    bindings: Vec<Value>,
}

pub(crate) fn migrate(migration: &mut Migration<'_>) -> Result<(), ProjectError> {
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
                    // Carry legacy color bounds as raw limits until the v10 migration.
                    let color_limits = schema
                        .as_object_mut()
                        .filter(|schema| {
                            schema.get("type").and_then(Value::as_str) == Some("color")
                        })
                        .and_then(|schema| schema.remove("constraints"));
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
    migration.format_version = 2;
    Ok(())
}

//! Use a single editor setting for string arguments.
use serde::Deserialize;
use serde_json::{Map, Value};

use super::{ProjectError, entries, invalid_format};

pub(super) fn normalize_argument_editors(
    file: &mut Map<String, Value>,
) -> Result<(), ProjectError> {
    for scene in entries(file.get_mut("scenes"), "scenes")? {
        // Version 1 stored arguments directly, before scene variables existed.
        if let Some(arguments) = scene.get_mut("arguments") {
            for argument in entries(Some(arguments), "scene arguments")? {
                normalize_editor(argument)?;
            }
            continue;
        }
        for variable in entries(scene.get_mut("variables"), "scene variables")? {
            if let Some(source) = variable.get_mut("source")
                && source["kind"] == "argument"
            {
                normalize_editor(source)?;
            }
        }
    }
    Ok(())
}

fn normalize_editor(argument: &mut Value) -> Result<(), ProjectError> {
    let Some(ui) = argument
        .pointer_mut("/schema/ui")
        .and_then(Value::as_object_mut)
    else {
        return Ok(());
    };
    if ui.get("editor") == Some(&Value::Null) {
        ui.remove("editor");
    }
    if let Some(multiline) = ui.remove("multiline")
        && bool::deserialize(multiline).map_err(invalid_format)?
    {
        // A font picker took precedence even when multiline was enabled.
        ui.entry("editor")
            .or_insert_with(|| Value::from("multi_line"));
    }
    Ok(())
}

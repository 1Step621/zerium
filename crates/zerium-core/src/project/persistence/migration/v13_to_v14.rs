//! Use a single editor setting for string arguments.
use serde::Deserialize;
use serde_json::Value;

use super::{Migration, ProjectError, entries, invalid_format};

pub(super) fn migrate(migration: &mut Migration<'_>) -> Result<(), ProjectError> {
    for scene in entries(migration.file.get_mut("scenes"), "scenes")? {
        for variable in entries(scene.get_mut("variables"), "scene variables")? {
            if let Some(source) = variable.get_mut("source")
                && source["kind"] == "argument"
            {
                normalize_editor(&mut source["schema"])?;
            }
        }
    }
    Ok(())
}

// Earlier migrations also decode argument schemas using the current editor type.
pub(super) fn normalize_editor(schema: &mut Value) -> Result<(), ProjectError> {
    let Some(ui) = schema.get_mut("ui").and_then(Value::as_object_mut) else {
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

//! Version 8 → 9: GIF export with looping enabled by default.
use serde_json::Value;

use crate::project::persistence::{ProjectError, migration::Migration};

pub(crate) fn migrate(migration: &mut Migration<'_>) -> Result<(), ProjectError> {
    let settings = migration
        .file
        .get_mut("export_settings")
        .and_then(Value::as_object_mut)
        .ok_or_else(|| ProjectError::InvalidData("Invalid export settings".into()))?;
    settings.insert("gif_loop".into(), Value::Bool(true));
    migration.format_version = 9;
    Ok(())
}

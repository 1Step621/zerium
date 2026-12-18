//! Version 7 → 8: automatic encoder selection.
use serde_json::Value;

use crate::project::persistence::{ProjectError, migration::Migration};

pub(crate) fn migrate(migration: &mut Migration<'_>) -> Result<(), ProjectError> {
    let settings = migration
        .file
        .get_mut("export_settings")
        .and_then(Value::as_object_mut)
        .ok_or_else(|| ProjectError::InvalidData("Invalid export settings".into()))?;
    settings.remove("encoder");
    migration.format_version = 8;
    Ok(())
}

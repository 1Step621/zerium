//! Version 6 → 7: project-owned export settings.
use crate::project::{
    ExportSettings,
    persistence::{ProjectError, migration::Migration},
};

pub(crate) fn migrate(migration: &mut Migration<'_>) -> Result<(), ProjectError> {
    let file = &mut migration.file;
    file.insert(
        "export_settings".into(),
        serde_json::to_value(ExportSettings::default()).map_err(|error| {
            ProjectError::InvalidFormat {
                message: "Invalid export settings".into(),
                source: error,
            }
        })?,
    );
    migration.format_version = 7;
    Ok(())
}

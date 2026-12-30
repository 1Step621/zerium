//! Persisted representations and checked reconstruction; filesystem I/O lives in app::project::file.
mod clipboard;
mod error;
mod items;
mod migration;
mod project;
mod properties;
mod scene;
mod scene_definitions;

use std::path::{Path, PathBuf};

pub use clipboard::{decode_timeline_clipboard, encode_timeline_clipboard};
pub use error::ProjectError;
pub use migration::migrate_spline_defaults;
pub use project::{LoadedProject, PROJECT_EXTENSION, decode, encode};
pub use scene::{LoadedScene, SCENE_FILE_SUFFIX, decode_scene, encode_scene};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::plugin::PluginRegistry;

const FORMAT_VERSION: u32 = 16;

pub enum LoadedDocument {
    Project(LoadedProject),
    Scene(LoadedScene),
}

#[derive(Clone, Copy, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum DocumentKind {
    #[default]
    Project,
    Scene,
}

/// Current-format JSON: borrowed from an up-to-date file or produced by migration.
enum CurrentJson<'a> {
    Text(&'a str),
    Value(serde_json::Value),
}

impl CurrentJson<'_> {
    fn deserialize<T: DeserializeOwned>(self) -> Result<T, serde_json::Error> {
        match self {
            Self::Text(source) => serde_json::from_str(source),
            Self::Value(value) => serde_json::from_value(value),
        }
    }
}

/// The filename is only a convention; the file contents determine how it opens.
pub fn decode_document(
    source: &str,
    path: &Path,
    plugins: &PluginRegistry,
) -> Result<LoadedDocument, ProjectError> {
    let (kind, current) = migration::document(source, plugins)?;
    match kind {
        DocumentKind::Project => {
            project::load_current(current, path, plugins).map(LoadedDocument::Project)
        }
        DocumentKind::Scene => {
            scene::load_current(current, path, plugins).map(LoadedDocument::Scene)
        }
    }
}

fn invalid_format(source: serde_json::Error) -> ProjectError {
    ProjectError::InvalidFormat {
        message: format!("Invalid Zerium file format: {source}"),
        source,
    }
}

fn make_relative(path: &Path, project_path: &Path) -> PathBuf {
    let Some(directory) = project_path.parent() else {
        return path.to_path_buf();
    };
    path.strip_prefix(directory)
        .map(Path::to_path_buf)
        .unwrap_or_else(|_| path.to_path_buf())
}

fn resolve_path(path: &Path, project_path: &Path) -> PathBuf {
    if path.is_absolute() {
        return path.to_path_buf();
    }
    project_path
        .parent()
        .map(|directory| directory.join(path))
        .unwrap_or_else(|| path.to_path_buf())
}

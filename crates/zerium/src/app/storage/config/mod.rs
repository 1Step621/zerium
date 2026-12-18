//! User-selected settings. Unspecified options follow the application's defaults.

pub(crate) mod defaults;
mod migration;

use std::{
    io,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::app::storage::{JsonStore, config::defaults::CreationDefaults};

pub(crate) type ConfigStore = JsonStore<AppConfig>;

const FORMAT_VERSION: u32 = 2;

impl ConfigStore {
    pub(crate) fn load_config() -> io::Result<Self> {
        Self::load_with("config.json", migration::decode)
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(default)]
pub(crate) struct AppConfig {
    format_version: u32,
    #[serde(skip_serializing_if = "CreationDefaults::is_empty")]
    pub(crate) creation_defaults: CreationDefaults,
    #[serde(skip_serializing_if = "SceneLibrary::is_empty")]
    pub(crate) scene_library: SceneLibrary,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) language: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) show_support_reminder: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) theme_mode: Option<ui::ThemeMode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) accent_color: Option<AccentColor>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            format_version: FORMAT_VERSION,
            creation_defaults: CreationDefaults::default(),
            scene_library: SceneLibrary::default(),
            language: None,
            show_support_reminder: None,
            theme_mode: None,
            accent_color: None,
        }
    }
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(transparent)]
pub(crate) struct SceneLibrary {
    files: Vec<PathBuf>,
}

impl SceneLibrary {
    pub(crate) fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    pub(crate) fn files(&self) -> &[PathBuf] {
        &self.files
    }

    pub(crate) fn add(&mut self, paths: Vec<PathBuf>) {
        for path in paths {
            if !self.files.contains(&path) {
                self.files.push(path);
            }
        }
        self.files.sort_by_cached_key(|path| {
            path.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_lowercase()
        });
    }

    pub(crate) fn remove(&mut self, path: &Path) {
        self.files.retain(|entry| entry != path);
    }
}

#[derive(Clone, Copy, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum AccentColor {
    #[default]
    Orange,
    Teal,
    Red,
    Pink,
    Purple,
    Yellow,
}

impl AccentColor {
    pub(crate) const ALL: [Self; 6] = [
        Self::Orange,
        Self::Teal,
        Self::Red,
        Self::Pink,
        Self::Purple,
        Self::Yellow,
    ];
}

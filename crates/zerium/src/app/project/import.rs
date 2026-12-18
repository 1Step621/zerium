//! Media import routing for item creation.
use std::{
    borrow::Cow,
    path::{Path, PathBuf},
};

use gpui::{App, AppContext as _, AsyncApp, Entity, Task};
use rayon::{ThreadPoolBuilder, prelude::*};
use rust_i18n::t;
use zerium_core::{
    media::{ImportedFile, MediaInputReference, MediaSource, MediaTarget},
    plugin::{ItemSchema, PluginRegistry},
    project::{ItemId, LayerId, PropertyOverride, TimelineEditor},
    time::Frame,
};

use crate::{
    app::{
        project::{ProjectActivity, ProjectSession, ProjectSessionEntityExt as _},
        storage::config::defaults::{self, DefaultsTarget},
    },
    engine::input::prepare_import,
};

#[derive(Clone)]
pub(crate) struct FileImportTarget {
    pub(crate) plugin_id: String,
    pub(crate) item_id: String,
    pub(crate) property_id: String,
}

impl FileImportTarget {
    pub(crate) fn for_path(path: &Path, plugins: &PluginRegistry) -> Option<Self> {
        for ((plugin_id, item_id), item) in plugins.items() {
            if let Some(input) = item.import_property(path) {
                return Some(Self {
                    plugin_id: plugin_id.to_owned(),
                    item_id: item_id.to_owned(),
                    property_id: input.id().to_owned(),
                });
            }
        }
        None
    }
}

#[derive(Clone)]
pub(crate) struct FileImport {
    pub(crate) path: PathBuf,
    pub(crate) target: FileImportTarget,
}

fn file_name(path: &Path) -> Cow<'_, str> {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
}

/// Return one import or user-facing failure per file, in request order.
fn prepare_files(
    files: Vec<FileImport>,
    plugins: &PluginRegistry,
) -> Vec<Result<ImportedFile, String>> {
    let pool = (files.len() > 1)
        .then(|| {
            ThreadPoolBuilder::new()
                .num_threads(files.len().min(4))
                .build()
        })
        .and_then(Result::ok);
    let prepare = |file: FileImport| {
        prepare_import(
            &file.path,
            plugins,
            &file.target.plugin_id,
            &file.target.item_id,
            &file.target.property_id,
        )
        .map_err(|error| format!("{}: {error}", file_name(&file.path)))
    };
    match pool {
        // Indexed parallel collection preserves the requested order.
        Some(pool) => pool.install(|| files.into_par_iter().map(prepare).collect()),
        None => files.into_iter().map(prepare).collect(),
    }
}

/// Application result; the caller decides how to present per-file failures.
pub(crate) struct ImportOutcome {
    pub(crate) added: Vec<ItemId>,
    pub(crate) errors: Vec<String>,
}

/// Keep project-operation ownership and application independent of the initiating panel.
pub(crate) fn import_files(
    files: Vec<FileImport>,
    layer: LayerId,
    start: Frame,
    editor: Entity<TimelineEditor>,
    session: Entity<ProjectSession>,
    cx: &mut App,
) -> Task<Option<ImportOutcome>> {
    let plugins = editor.read(cx).plugin_registry().clone();
    let scene_id = editor.read(cx).active_scene_id();
    let operation = session.begin_operation(cx, ProjectActivity::Import);
    cx.spawn(async move |cx: &mut AsyncApp| {
        let results = cx
            .background_spawn(async move { prepare_files(files, &plugins) })
            .await;
        if !session.read_with(cx, |session, _| session.operation_is_current(operation)) {
            return None;
        }
        let outcome = editor.update(cx, |editor, cx| {
            if editor.active_scene_id() != scene_id {
                return None;
            }
            let mut next_start = start;
            let mut outcome = ImportOutcome {
                added: Vec::new(),
                errors: Vec::new(),
            };
            for result in results {
                let imported = match result {
                    Ok(imported) => imported,
                    Err(error) => {
                        outcome.errors.push(error);
                        continue;
                    }
                };
                let overrides = import_defaults(&imported, cx);
                let name = file_name(&imported.file.path).into_owned();
                match editor.import_item(layer, next_start, imported, overrides) {
                    Ok(id) => {
                        next_start = editor.item(id).expect("imported item").end_exclusive();
                        outcome.added.push(id);
                    }
                    Err(error) => outcome.errors.push(format!("{name}: {error}")),
                }
            }
            if outcome.added.len() > 1 {
                editor.select_items(outcome.added.iter().copied().collect());
            }
            if !outcome.added.is_empty() {
                cx.notify();
            }
            Some(outcome)
        });
        session.finish_operation(cx, operation);
        outcome
    })
}

pub(crate) fn import_defaults(file: &ImportedFile, cx: &App) -> Vec<PropertyOverride> {
    defaults::overrides(
        cx,
        &DefaultsTarget::Item {
            plugin_id: file.plugin_id.clone(),
            item_id: file.source_id.clone(),
        },
    )
}

pub(crate) fn audio_source(schema: &ItemSchema) -> Option<MediaSource<'_>> {
    if schema.render().is_some() {
        return None;
    }
    let playback = schema.playback()?;
    let MediaInputReference::Audio(id) = &playback.source else {
        return None;
    };
    Some(schema.audio_input(id)?.media_source())
}

pub(crate) fn prepare_audio_folder(
    path: &Path,
    plugins: &PluginRegistry,
) -> Result<Vec<ImportedFile>, String> {
    let mut paths = Vec::new();
    for entry in std::fs::read_dir(path).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        if entry
            .file_type()
            .map_err(|error| error.to_string())?
            .is_file()
        {
            paths.push(entry.path());
        }
    }
    paths.sort();
    let mut files = Vec::new();
    for path in paths {
        let target = plugins.items().iter().find_map(|((plugin, item), schema)| {
            let source = audio_source(schema)?;
            schema
                .file_property(source.file)?
                .single_scalar()?
                .ui()
                .matches_file(&path)
                .then_some((plugin, item, source.file, source.reader))
        });
        let Some((plugin, item, property, reader)) = target else {
            continue;
        };
        let file = prepare_import(&path, plugins, plugin, item, property)
            .map_err(|error| format!("{}: {error}", path.display()))?;
        if file.file.asset(reader, MediaTarget::Audio).is_none() {
            return Err(t!("audio_placement.invalid_audio", name = path.display()).to_string());
        }
        files.push(file);
    }
    if files.is_empty() {
        return Err(t!("audio_placement.empty").to_string());
    }
    Ok(files)
}

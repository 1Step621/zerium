//! Preparation of the audio-only items used by layer placement.
use std::path::Path;

use rust_i18n::t;
use zerium_core::{
    media::{ImportedFile, MediaInputReference, MediaSource, MediaTarget},
    plugin::{ItemSchema, PluginRegistry},
};

use crate::engine::input::prepare_import;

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

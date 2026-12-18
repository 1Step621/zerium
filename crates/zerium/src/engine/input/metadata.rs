//! Metadata observations, refresh policy, and media import preparation.
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    path::{Path, PathBuf},
};

use zerium_core::{
    media::{
        FileMediaMetadata, ImportedFile, MediaDependency, MediaMetadataCache, MediaRevision,
        ProbedFile,
    },
    plugin::PluginRegistry,
};

use crate::engine::input::{MediaError, MediaReader};

/// Default observation for readers backed by a single regular file.
pub(super) fn read_file_revision(path: &Path) -> std::io::Result<MediaRevision> {
    let metadata = std::fs::metadata(path)?;
    if !metadata.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "Not a regular file",
        ));
    }
    Ok(MediaRevision::File {
        size: metadata.len(),
        modified: metadata.modified()?,
    })
}

#[derive(Default)]
pub(crate) struct MediaReadings {
    sources: BTreeSet<MediaDependency>,
    /// Suppress repeated failures until the source changes or is explicitly retried.
    failures: HashMap<MediaDependency, Option<MediaRevision>>,
    retries: HashSet<PathBuf>,
}

#[derive(Default)]
pub(crate) struct MediaRefresh {
    pub(crate) files: Vec<ProbedFile>,
    pub(crate) invalidated: Vec<MediaDependency>,
    pub(crate) errors: Vec<(MediaDependency, MediaError)>,
}

impl MediaReadings {
    /// Imports and exports require a successful observation of every requested source.
    pub(crate) fn probe(
        sources: BTreeSet<MediaDependency>,
        cache: &MediaMetadataCache,
    ) -> Result<Vec<ProbedFile>, MediaError> {
        let refresh = Self {
            sources,
            ..Self::default()
        }
        .refresh(cache);
        match refresh.errors.into_iter().next() {
            Some((_, error)) => Err(error),
            None => Ok(refresh.files),
        }
    }

    pub(crate) fn retry(&mut self, path: &Path) {
        self.retries.insert(path.to_owned());
    }

    /// Replace the observed sources, retaining failures only for remaining sources.
    pub(crate) fn set_sources(&mut self, sources: BTreeSet<MediaDependency>) {
        self.sources = sources;
        self.failures
            .retain(|source, _| self.sources.contains(source));
    }

    pub(crate) fn refresh(&mut self, cache: &MediaMetadataCache) -> MediaRefresh {
        let retries = std::mem::take(&mut self.retries);
        let mut files: BTreeMap<PathBuf, ProbedFile> = BTreeMap::new();
        let mut refresh = MediaRefresh::default();
        for source in &self.sources {
            let forced = retries.contains(&source.path);
            let previous = cache.reading(source);
            let observation = MediaReader::resolve(&source.reader_id).and_then(|reader| {
                reader
                    .revision(&source.path)
                    .map(|revision| (reader, revision))
                    .map_err(|error| {
                        MediaError::External(format!("'{}': {error}", source.path.display()))
                    })
            });
            let observed = observation.as_ref().ok().copied();
            let revision = observed.map(|(_, revision)| revision);
            if !forced {
                if previous.is_some_and(|reading| Some(reading.revision) == revision) {
                    // A missing file can return with the exact cached revision.
                    self.failures.remove(source);
                    continue;
                }
                if self.failures.get(source) == Some(&revision) {
                    continue;
                }
            }
            let result =
                observation.and_then(|(reader, revision)| probe_file(source, reader, revision));
            match result {
                Ok(reading) => {
                    self.failures.remove(source);
                    if previous != Some(&reading) {
                        files
                            .entry(source.path.clone())
                            .or_insert_with(|| ProbedFile {
                                path: source.path.clone(),
                                media: Vec::new(),
                            })
                            .media
                            .push(reading);
                    }
                }
                Err(error) => {
                    self.failures.insert(source.clone(), revision);
                    // An observed replacement that cannot be interpreted must not
                    // keep displaying decoded pixels from the previous revision.
                    // Missing files retain their observation until they reappear.
                    if previous.is_some()
                        && observed.is_some_and(|(reader, _)| reader.revision(&source.path).is_ok())
                    {
                        refresh.invalidated.push(source.clone());
                    }
                    refresh.errors.push((source.clone(), error));
                }
            }
        }
        refresh.files = files.into_values().collect();
        refresh
    }
}

fn probe_file(
    source: &MediaDependency,
    reader: MediaReader,
    revision: MediaRevision,
) -> Result<FileMediaMetadata, MediaError> {
    let metadata = reader.probe(&source.path, source.target)?;
    if metadata
        .as_ref()
        .is_some_and(|metadata| !metadata.accepts(source.target))
    {
        return Err(MediaError::InvalidInput(format!(
            "Media reader '{}' returned invalid metadata",
            source.reader_id
        )));
    }
    let after = reader.revision(&source.path).ok();
    if after != Some(revision) {
        return Err(MediaError::External(format!(
            "'{}' changed while it was being read",
            source.path.display()
        )));
    }
    Ok(FileMediaMetadata {
        reader: source.reader_id.clone(),
        target: source.target,
        revision,
        metadata,
    })
}

/// Discover every interpretation before committing an imported source. Import
/// errors have the same semantics regardless of the property's picker UI.
pub(crate) fn prepare_import(
    path: &Path,
    plugins: &PluginRegistry,
    plugin_id: &str,
    item_id: &str,
    property_id: &str,
) -> Result<ImportedFile, MediaError> {
    let item = plugins.item(plugin_id, item_id).ok_or_else(|| {
        MediaError::InvalidInput(format!("Item '{plugin_id}:{item_id}' is not registered"))
    })?;
    if item.file_property(property_id).is_none() {
        return Err(MediaError::InvalidInput(format!(
            "File property '{property_id}' was not found"
        )));
    }
    let sources = item
        .media_sources()
        .into_iter()
        .filter(|source| source.file == property_id)
        .map(|source| MediaDependency {
            path: path.to_owned(),
            reader_id: source.reader.to_owned(),
            target: source.input.target(),
        })
        .collect();
    let file = MediaReadings::probe(sources, &MediaMetadataCache::default())?
        .into_iter()
        .next()
        .unwrap_or_else(|| ProbedFile {
            path: path.to_owned(),
            media: Vec::new(),
        });
    Ok(ImportedFile {
        plugin_id: plugin_id.to_owned(),
        source_id: item_id.to_owned(),
        property_id: property_id.to_owned(),
        file,
    })
}

impl MediaRefresh {
    /// Discard observations superseded by imports or another refresh since probing began.
    pub(crate) fn retain_unmodified(
        &mut self,
        baseline: &MediaMetadataCache,
        current: &MediaMetadataCache,
    ) {
        self.invalidated
            .retain(|source| current.reading(source) == baseline.reading(source));
        for file in &mut self.files {
            file.media.retain(|reading| {
                let before = baseline
                    .file(&file.path)
                    .and_then(|file| file.reading(&reading.reader, reading.target));
                let now = current
                    .file(&file.path)
                    .and_then(|file| file.reading(&reading.reader, reading.target));
                before == now
            });
        }
        self.files.retain(|file| !file.media.is_empty());
        self.errors
            .retain(|(source, _)| current.reading(source) == baseline.reading(source));
    }
}

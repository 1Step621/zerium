//! Native stream metadata, reader-result validation, and cached probe results.
use crate::media::MediaMetadataError;

use std::{
    collections::{BTreeMap, HashSet, btree_map::Entry},
    path::{Path, PathBuf},
    sync::Arc,
    time::SystemTime,
};

use crate::{
    media::{MediaAsset, MediaDependency, MediaTarget},
    time::{FrameRate, Time},
};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum MediaKind {
    Video {
        width: u32,
        height: u32,
        /// Encoded media type, such as `video/x-h264`, when reported by the reader.
        codec: Option<String>,
        /// Nominal cadence, if reported by the stream. Variable-rate streams
        /// may omit it; decoded timestamps define their frame intervals.
        frame_rate: Option<FrameRate>,
        /// Estimated count when a nominal cadence is available.
        frame_count: Option<u64>,
    },
    Audio {
        channels: Option<u32>,
        sample_rate: Option<u32>,
    },
    Image {
        width: u32,
        height: u32,
    },
    ImageSequence {
        width: u32,
        height: u32,
        frame_rate: FrameRate,
        /// File names relative to the source directory at the observed revision.
        frames: Arc<[PathBuf]>,
    },
}

impl MediaKind {
    pub const fn dimensions(&self) -> Option<[u32; 2]> {
        match self {
            Self::Video { width, height, .. }
            | Self::Image { width, height }
            | Self::ImageSequence { width, height, .. } => Some([*width, *height]),
            Self::Audio { .. } => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaMetadata {
    /// Source duration. Still images have no time axis and report zero;
    /// the document decides their initial placement length.
    pub duration: Time,
    pub kind: MediaKind,
}

impl MediaMetadata {
    fn validate(&self) -> Result<(), MediaMetadataError> {
        if self.duration < Time::ZERO {
            return Err(MediaMetadataError::InvalidDuration);
        }
        if let MediaKind::Video { .. } | MediaKind::Audio { .. } | MediaKind::ImageSequence { .. } =
            self.kind
            && self.duration == Time::ZERO
        {
            return Err(MediaMetadataError::InvalidDuration);
        }
        if self
            .kind
            .dimensions()
            .is_some_and(|[width, height]| width == 0 || height == 0)
        {
            return Err(MediaMetadataError::InvalidDimensions);
        }
        match self.kind {
            MediaKind::ImageSequence { ref frames, .. } => {
                let mut seen = HashSet::new();
                if frames.is_empty()
                    || !frames.iter().all(|path| {
                        let mut components = path.components();
                        let Some(std::path::Component::Normal(_)) = components.next() else {
                            return false;
                        };
                        components.next().is_none() && seen.insert(path)
                    })
                {
                    return Err(MediaMetadataError::InvalidImageSequence);
                }
            }
            MediaKind::Video {
                frame_count: Some(0),
                ..
            } => {
                return Err(MediaMetadataError::EmptyVideo);
            }
            MediaKind::Audio {
                channels,
                sample_rate,
            } if channels == Some(0) || sample_rate == Some(0) => {
                return Err(MediaMetadataError::InvalidAudio);
            }
            _ => {}
        }
        Ok(())
    }

    pub fn accepts(&self, target: MediaTarget) -> bool {
        if let (
            MediaTarget::Visual,
            MediaKind::Video { .. } | MediaKind::Image { .. } | MediaKind::ImageSequence { .. },
        )
        | (MediaTarget::Audio, MediaKind::Audio { .. }) = (target, &self.kind)
        {
            self.validate().is_ok()
        } else {
            false
        }
    }
}

/// One reader's interpretation of a file. A missing stream is a successful
/// probe, e.g. a video without audio.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileMediaMetadata {
    pub reader: String,
    pub target: MediaTarget,
    pub revision: MediaRevision,
    pub metadata: Option<MediaMetadata>,
}

/// Identifies the on-disk contents used by readers and decoded media caches.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MediaRevision {
    File { size: u64, modified: SystemTime },
    Directory { fingerprint: u64 },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProbedFile {
    pub path: PathBuf,
    pub media: Vec<FileMediaMetadata>,
}

impl ProbedFile {
    fn is_valid(&self) -> bool {
        let mut keys = HashSet::new();
        !self.path.as_os_str().is_empty()
            && self.media.iter().all(|reading| {
                !reading.reader.is_empty()
                    && keys.insert((&reading.reader, reading.target))
                    && reading
                        .metadata
                        .as_ref()
                        .is_none_or(|metadata| metadata.accepts(reading.target))
            })
    }

    /// Returns a reader's probe result, including successful probes with no stream.
    pub fn reading(&self, reader: &str, target: MediaTarget) -> Option<&FileMediaMetadata> {
        self.media
            .iter()
            .find(|reading| reading.reader == reader && reading.target == target)
    }

    pub fn asset(&self, reader: &str, target: MediaTarget) -> Option<MediaAsset> {
        let reading = self.reading(reader, target)?;
        let metadata = reading.metadata.as_ref()?;
        Some(MediaAsset {
            path: self.path.clone(),
            revision: reading.revision,
            reader_id: reader.to_owned(),
            duration: metadata.duration,
            kind: metadata.kind.clone(),
        })
    }
}

/// Derived reader results, separate from file property values and edit history.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MediaMetadataCache(BTreeMap<PathBuf, ProbedFile>);

impl MediaMetadataCache {
    pub fn file(&self, path: &Path) -> Option<&ProbedFile> {
        self.0.get(path)
    }

    pub(super) fn asset(
        &self,
        path: &Path,
        reader: &str,
        target: MediaTarget,
    ) -> Option<MediaAsset> {
        self.0.get(path)?.asset(reader, target)
    }

    pub fn reading(&self, source: &MediaDependency) -> Option<&FileMediaMetadata> {
        self.file(&source.path)?
            .reading(&source.reader_id, source.target)
    }

    /// Apply one observation batch, removing only the affected reader results.
    pub(crate) fn update(&mut self, files: &[ProbedFile], invalidated: &[MediaDependency]) -> bool {
        let mut changed = false;
        for source in invalidated {
            changed |= self.invalidate(source);
        }
        for file in files {
            changed |= self.record(file);
        }
        changed
    }

    fn invalidate(&mut self, source: &MediaDependency) -> bool {
        let Some(file) = self.0.get_mut(&source.path) else {
            return false;
        };
        let count = file.media.len();
        file.media.retain(|reading| {
            reading.reader != source.reader_id || reading.target != source.target
        });
        let changed = file.media.len() != count;
        if file.media.is_empty() {
            self.0.remove(&source.path);
        }
        changed
    }

    fn record(&mut self, file: &ProbedFile) -> bool {
        if !file.is_valid() {
            return false;
        }
        let current = match self.0.entry(file.path.clone()) {
            Entry::Vacant(entry) => {
                entry.insert(file.clone());
                return true;
            }
            Entry::Occupied(entry) => entry.into_mut(),
        };
        let mut changed = false;
        for reading in &file.media {
            if let Some(previous) = current.media.iter_mut().find(|previous| {
                previous.reader == reading.reader && previous.target == reading.target
            }) {
                if previous != reading {
                    *previous = reading.clone();
                    changed = true;
                }
            } else {
                current.media.push(reading.clone());
                changed = true;
            }
        }
        changed
    }
}

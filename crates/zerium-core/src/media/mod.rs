//! Media assets, reader metadata, and source playback.
mod error;
pub use error::{MediaMetadataError, MediaPlaybackError};
mod mapping;
mod metadata;
mod playback;
mod samples;

use std::{borrow::Borrow, path::PathBuf};

pub use mapping::TimeMapping;
pub use playback::{AudioPlayback, MediaEndBehavior, MediaPlayback, MediaSample};
pub use samples::SampleClock;

pub use self::metadata::{
    FileMediaMetadata, MediaKind, MediaMetadata, MediaMetadataCache, MediaRevision, ProbedFile,
};
use crate::{
    property::ScalarValue,
    time::{Frame, FrameRate, Time},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MediaTarget {
    Visual,
    Audio,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct MediaAsset {
    pub reader_id: String,
    pub path: PathBuf,
    pub revision: MediaRevision,
    pub duration: Time,
    pub kind: MediaKind,
}

/// A file and the reader interpretation needed to discover its metadata.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MediaDependency {
    pub path: PathBuf,
    pub reader_id: String,
    pub target: MediaTarget,
}

/// Identifies an interpreted input, independently of its file property.
#[derive(Clone, Debug, serde::Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(
    tag = "type",
    content = "id",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum MediaInputReference {
    Media(String),
    Audio(String),
}

impl MediaInputReference {
    pub const fn target(&self) -> MediaTarget {
        match self {
            Self::Media(_) => MediaTarget::Visual,
            Self::Audio(_) => MediaTarget::Audio,
        }
    }
}

/// The reader and file selected by a capability, rather than by the file type.
#[derive(Clone, Debug)]
pub struct MediaSource<'a> {
    pub input: MediaInputReference,
    pub file: &'a str,
    pub reader: &'a str,
    pub frame_rate: Option<&'a str>,
}

impl MediaSource<'_> {
    pub fn asset<T: Borrow<ScalarValue>>(
        &self,
        cache: &MediaMetadataCache,
        mut value: impl FnMut(&str) -> Option<T>,
    ) -> Option<MediaAsset> {
        let mut asset = cache.asset(
            value(self.file)?.borrow().as_file()?,
            self.reader,
            self.input.target(),
        )?;
        self.apply_frame_rate(&mut asset, |id| value(id)?.borrow().as_f32())?;
        Some(asset)
    }

    pub(crate) fn apply_frame_rate(
        &self,
        asset: &mut MediaAsset,
        read_fps: impl FnOnce(&str) -> Option<f32>,
    ) -> Option<()> {
        if let (
            Some(property),
            MediaKind::ImageSequence {
                frame_rate, frames, ..
            },
        ) = (self.frame_rate, &mut asset.kind)
        {
            let fps = read_fps(property)?;
            if !fps.is_finite() || !(0.001..=1000.).contains(&fps) {
                return None;
            }
            *frame_rate = FrameRate::from_fps(fps)?;
            asset.duration = Time::from_frame(Frame::new(frames.len() as u64), *frame_rate);
        }
        Some(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportedFile {
    pub plugin_id: String,
    pub source_id: String,
    pub property_id: String,
    pub file: ProbedFile,
}

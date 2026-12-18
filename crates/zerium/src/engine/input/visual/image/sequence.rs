//! A directory of still images, read in natural filename order.
use std::{
    cmp::Ordering,
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering as AtomicOrdering},
    },
};

use zerium_core::{
    media::{MediaKind, MediaMetadata, MediaRevision},
    time::{Frame, FrameRate, Time},
};

use crate::engine::input::{
    DecodedFrame, FrameCache, MediaError,
    visual::image::raster::{decode_image, image_dimensions, rgba_frame},
};

fn is_image(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            ["png", "jpg", "jpeg", "webp", "bmp", "tif", "tiff"]
                .iter()
                .any(|allowed| allowed.eq_ignore_ascii_case(extension))
        })
}

fn image_paths(directory: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut paths = Vec::new();
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let path = entry.path();
        if !entry.file_name().as_encoded_bytes().starts_with(b".")
            && is_image(&path)
            && entry.file_type()?.is_file()
        {
            paths.push(path);
        }
    }
    paths.sort_by(|left, right| natural_name_cmp(left, right));
    Ok(paths)
}

// Compare digit runs by magnitude, without parsing into a bounded integer.
fn natural_name_cmp(left: &Path, right: &Path) -> Ordering {
    let left = left
        .file_name()
        .expect("image file name")
        .as_encoded_bytes();
    let right = right
        .file_name()
        .expect("image file name")
        .as_encoded_bytes();
    let (mut a, mut b) = (left, right);
    let mut padding_order = Ordering::Equal;
    while let (Some(&x), Some(&y)) = (a.first(), b.first()) {
        let order = if x.is_ascii_digit() && y.is_ascii_digit() {
            let a_len = a.iter().take_while(|byte| byte.is_ascii_digit()).count();
            let b_len = b.iter().take_while(|byte| byte.is_ascii_digit()).count();
            let number_a = &a[..a_len];
            let number_b = &b[..b_len];
            let number_a = &number_a[number_a.iter().take_while(|&&byte| byte == b'0').count()..];
            let number_b = &number_b[number_b.iter().take_while(|&&byte| byte == b'0').count()..];
            let order = number_a
                .len()
                .cmp(&number_b.len())
                .then_with(|| number_a.cmp(number_b));
            padding_order = padding_order.then_with(|| a_len.cmp(&b_len));
            a = &a[a_len..];
            b = &b[b_len..];
            order
        } else {
            a = &a[1..];
            b = &b[1..];
            x.to_ascii_lowercase().cmp(&y.to_ascii_lowercase())
        };
        if order != Ordering::Equal {
            return order;
        }
    }
    a.len()
        .cmp(&b.len())
        .then(padding_order)
        .then_with(|| left.cmp(right))
}

// A directory's mtime alone misses edits to existing images. Fingerprinting
// detects added, removed, or edited images and changes during discovery.
pub(in crate::engine::input) fn directory_revision(
    directory: &Path,
) -> std::io::Result<MediaRevision> {
    let mut fingerprint = DefaultHasher::new();
    fs::metadata(directory)?.modified()?.hash(&mut fingerprint);
    for path in image_paths(directory)? {
        let metadata = fs::metadata(&path)?;
        let time = metadata.modified()?;
        path.file_name().hash(&mut fingerprint);
        metadata.len().hash(&mut fingerprint);
        time.hash(&mut fingerprint);
    }
    Ok(MediaRevision::Directory {
        fingerprint: fingerprint.finish(),
    })
}

pub(in crate::engine::input) fn probe(path: &Path) -> Result<MediaMetadata, MediaError> {
    let paths = image_paths(path)
        .map_err(|error| path_error(path, MediaError::External(error.to_string())))?;
    if paths.is_empty() {
        return Err(MediaError::InvalidInput(format!(
            "'{}' contains no supported still images",
            path.display()
        )));
    }
    let mut dimensions = None;
    for image in &paths {
        let size = image_dimensions(image).map_err(|error| path_error(image, error))?;
        if dimensions.is_some_and(|expected| expected != size) {
            return Err(MediaError::InvalidInput(format!(
                "'{}' has different dimensions from the other images",
                image.display()
            )));
        }
        dimensions = Some(size);
    }
    let (width, height) = dimensions.expect("nonempty image sequence");
    let frame_rate = FrameRate::FPS_30;
    let duration = Time::from_frame(Frame::new(paths.len() as u64), frame_rate);
    let frames = paths
        .into_iter()
        .map(|path| PathBuf::from(path.file_name().expect("image name")))
        .collect();
    Ok(MediaMetadata {
        duration,
        kind: MediaKind::ImageSequence {
            width,
            height,
            frame_rate,
            frames,
        },
    })
}

fn path_error(path: &Path, error: MediaError) -> MediaError {
    match error {
        MediaError::Cancelled => MediaError::Cancelled,
        error => MediaError::External(format!("'{}': {error}", path.display())),
    }
}

pub(in crate::engine::input::visual) struct SequenceDecodeSession {
    directory: PathBuf,
    source_size: (u32, u32),
    frame_rate: FrameRate,
    frames: Arc<[PathBuf]>,
    cached: FrameCache<usize>,
}

impl SequenceDecodeSession {
    pub(in crate::engine::input::visual) fn new(
        directory: PathBuf,
        source_size: (u32, u32),
        frame_rate: FrameRate,
        frames: Arc<[PathBuf]>,
    ) -> Result<Self, MediaError> {
        if source_size.0 == 0 || source_size.1 == 0 || frames.is_empty() {
            return Err(MediaError::InvalidInput(
                "Invalid image sequence dimensions or frame list".into(),
            ));
        }
        Ok(Self {
            directory,
            source_size,
            frame_rate,
            frames,
            cached: FrameCache::new(),
        })
    }

    fn frame_time(&self, index: usize) -> Time {
        Time::from_frame(Frame::new(index as u64), self.frame_rate)
    }

    pub(in crate::engine::input::visual) fn decode_at(
        &mut self,
        time: Time,
        cancelled: &AtomicBool,
    ) -> Result<DecodedFrame, MediaError> {
        if cancelled.load(AtomicOrdering::Acquire) {
            return Err(MediaError::Cancelled);
        }
        if time >= self.frame_time(self.frames.len()) {
            return Err(MediaError::InvalidInput(
                "Image sequence time is past the last frame".into(),
            ));
        }
        let index = time.frames(self.frame_rate).floor() as usize;
        let index = index.min(self.frames.len() - 1);
        let frame = self.cached.get_or_render(index, |&index| {
            let path = self.directory.join(&self.frames[index]);
            let image = decode_image(&path, cancelled).map_err(|error| path_error(&path, error))?;
            if (image.width(), image.height()) != self.source_size {
                return Err(MediaError::InvalidInput(format!(
                    "'{}' has changed dimensions",
                    path.display()
                )));
            }
            rgba_frame(image.into_rgba8(), cancelled)
        })?;
        let start = self.frame_time(index);
        let end = self.frame_time(index + 1);
        Ok(DecodedFrame {
            presentation_time: start,
            end_time: end,
            frame,
        })
    }
}

//! A directory of still images, read in natural filename order.
use std::{
    cmp::Ordering,
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
};

use zerium_core::{
    media::{MediaKind, MediaMetadata, MediaRevision},
    time::{Frame, FrameRate, Time},
};

use super::FrameContext;
use crate::engine::input::{
    DecodedFrame, MediaError,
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

pub(super) fn decode_at(
    directory: &Path,
    source_size: (u32, u32),
    frame_rate: FrameRate,
    frames: &[PathBuf],
    context: &FrameContext<'_>,
) -> Result<DecodedFrame, MediaError> {
    let frame_time = |index: usize| Time::from_frame(Frame::new(index as u64), frame_rate);
    let time = context.time();
    if frames.is_empty() || time >= frame_time(frames.len()) {
        return Err(MediaError::InvalidInput(
            "Image sequence time is past the last frame".into(),
        ));
    }
    let index = (time.frames(frame_rate).floor() as usize).min(frames.len() - 1);
    let start = frame_time(index);
    let frame = context.cached(start, || {
        let path = directory.join(&frames[index]);
        let image =
            decode_image(&path, context.cancelled).map_err(|error| path_error(&path, error))?;
        if image.dimensions() != source_size {
            return Err(MediaError::InvalidInput(format!(
                "'{}' has changed dimensions",
                path.display()
            )));
        }
        rgba_frame(image, context.cancelled)
    })?;
    Ok(DecodedFrame {
        presentation_time: start,
        end_time: frame_time(index + 1),
        frame,
    })
}

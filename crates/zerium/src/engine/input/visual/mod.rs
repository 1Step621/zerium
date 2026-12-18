//! Visual media: shared frames and decode sessions, with image and video implementations.
use std::{
    collections::{BTreeMap, HashMap},
    hash::Hash,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use zerium_core::{
    media::{MediaAsset, MediaKind, MediaPlayback},
    time::Time,
};

use crate::engine::{
    GpuContext,
    input::{MediaError, MediaReader},
};

pub(super) mod image;
mod video;

pub(super) use self::video::VideoLayout;
pub(crate) use self::video::{
    PixelPlane, VideoColor, VideoColorConversion, VideoFrame, VideoGeometry, VideoPixels,
    YuvConversion, YuvFormat, yuv_format,
};
use self::{
    image::{RasterDecodeSession, SequenceDecodeSession, SvgDecodeSession},
    video::VideoDecodeSession,
};

/// The same asset at the same raster size can supply several playback clocks.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct FrameSource {
    pub(crate) asset: MediaAsset,
    pub(crate) size: RasterSize,
}

/// The pixels needed from a source, independent of which decoder supplies them.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct FrameRequest {
    pub(crate) source: FrameSource,
    pub(crate) time: Time,
}

impl FrameRequest {
    pub(crate) fn new(
        asset: MediaAsset,
        playback: MediaPlayback,
        local_time: Time,
        size: RasterSize,
    ) -> Option<Self> {
        let time = if let MediaKind::Video { .. }
        | MediaKind::Audio { .. }
        | MediaKind::ImageSequence { .. } = asset.kind
        {
            playback.sample(local_time, asset.duration)?.time
        } else {
            Time::ZERO
        };
        let size = match asset.kind {
            MediaKind::Video { width, height, .. }
            | MediaKind::ImageSequence { width, height, .. } => RasterSize {
                max_width: width,
                max_height: height,
            },
            _ => size,
        };
        Some(Self {
            source: FrameSource { asset, size },
            time,
        })
    }
}

enum Decoder {
    Video(Box<VideoDecodeSession>),
    Sequence(SequenceDecodeSession),
    Raster(RasterDecodeSession),
    Svg(Box<SvgDecodeSession>),
}

impl Decoder {
    fn open(asset: &MediaAsset, gpu: Option<&GpuContext>) -> Result<Self, MediaError> {
        let reader = MediaReader::resolve(&asset.reader_id)?;
        match (reader, &asset.kind) {
            (MediaReader::Video, MediaKind::Video { .. }) => Ok(Self::Video(Box::new(
                VideoDecodeSession::new(asset.clone(), gpu),
            ))),
            (
                MediaReader::ImageSequence,
                MediaKind::ImageSequence {
                    width,
                    height,
                    frame_rate,
                    frames,
                },
            ) => SequenceDecodeSession::new(
                asset.path.clone(),
                (*width, *height),
                *frame_rate,
                frames.clone(),
            )
            .map(Self::Sequence),
            (MediaReader::Raster, MediaKind::Image { width, height }) => Ok(Self::Raster(
                RasterDecodeSession::new(asset.path.clone(), (*width, *height)),
            )),
            (MediaReader::Svg, MediaKind::Image { .. }) => SvgDecodeSession::open(&asset.path)
                .map(Box::new)
                .map(Self::Svg),
            (_, MediaKind::Audio { .. }) => Err(MediaError::Unsupported(
                "Cannot create a video decoder from audio media".into(),
            )),
            (_, MediaKind::Image { .. }) => Err(MediaError::Unsupported(
                "This media reader does not support still image decoding".into(),
            )),
            (MediaReader::Video, _) => Err(MediaError::InvalidInput(
                "Video reader requires video media".into(),
            )),
            (MediaReader::ImageSequence, _) => Err(MediaError::InvalidInput(
                "Image sequence reader requires image sequence media".into(),
            )),
            _ => Err(MediaError::Unsupported(
                "This media reader does not support video decoding".into(),
            )),
        }
    }
}

#[derive(Default)]
pub(crate) struct VisualDecodeSession {
    session: Option<(MediaAsset, Decoder)>,
}

impl VisualDecodeSession {
    pub(crate) fn decode(
        &mut self,
        request: &FrameRequest,
        gpu: Option<&GpuContext>,
        cancelled: &AtomicBool,
    ) -> Result<DecodedFrame, MediaError> {
        if cancelled.load(Ordering::Acquire) {
            return Err(MediaError::Cancelled);
        }
        let asset = &request.source.asset;
        if self
            .session
            .as_ref()
            .is_none_or(|(current, _)| current != asset)
        {
            self.session = None;
            let decoder = Decoder::open(asset, gpu)?;
            self.session = Some((asset.clone(), decoder));
        }
        let (asset, decoder) = self.session.as_mut().expect("decoder was opened above");
        let frame = match decoder {
            Decoder::Video(decoder) => return decoder.decode_at(request.time, cancelled),
            Decoder::Sequence(decoder) => return decoder.decode_at(request.time, cancelled),
            Decoder::Raster(decoder) => decoder.render(request.source.size, cancelled)?,
            Decoder::Svg(decoder) => decoder.render(request.source.size, cancelled)?,
        };
        Ok(DecodedFrame {
            presentation_time: Time::ZERO,
            end_time: asset.duration,
            frame,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct RasterSize {
    pub(crate) max_width: u32,
    pub(crate) max_height: u32,
}

impl RasterSize {
    pub(crate) fn fit(self, (source_width, source_height): (u32, u32)) -> Option<(u32, u32)> {
        if source_width == 0 || source_height == 0 || self.max_width == 0 || self.max_height == 0 {
            return None;
        }
        let scale = (f64::from(self.max_width) / f64::from(source_width))
            .min(f64::from(self.max_height) / f64::from(source_height))
            .min(1.);
        Some((
            (f64::from(source_width) * scale).round().max(1.) as u32,
            (f64::from(source_height) * scale).round().max(1.) as u32,
        ))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DecodedFrame {
    pub(crate) presentation_time: Time,
    end_time: Time,
    /// Preserve the decoded image's identity through selection, preview and export.
    pub(crate) frame: Arc<VisualFrame>,
}

impl DecodedFrame {
    // PTS is rounded to nanoseconds. Use this same boundary for the start
    // of a picture and the exclusive end of its predecessor.
    fn coverage_start(&self) -> Time {
        self.presentation_time - Time::new(1e-9).expect("finite timestamp tolerance")
    }

    pub(crate) fn covers(&self, time: Time) -> bool {
        if self.end_time == self.presentation_time {
            return time == self.presentation_time;
        }
        self.coverage_start() <= time && time < self.end_time
    }
}

/// CPU pixels or GPU-decoded textures. Video stays in YUV or on the GPU
/// until upload; images and text use display-encoded, straight-alpha RGBA8.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct VisualFrame {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) data: FrameData,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum FrameData {
    Rgba(Arc<[u8]>),
    Video(Arc<VideoFrame>),
}

impl VisualFrame {
    fn video(frame: VideoFrame) -> Self {
        let [width, height] = frame.geometry.display_size();
        Self {
            width,
            height,
            data: FrameData::Video(Arc::new(frame)),
        }
    }

    pub(crate) fn rgba(width: u32, height: u32, rgba: impl Into<Arc<[u8]>>) -> Self {
        Self {
            width,
            height,
            data: FrameData::Rgba(rgba.into()),
        }
    }

    /// Check the pixel layout independently of a consumer's GPU limits.
    pub(crate) fn validate(&self) -> Result<(), MediaError> {
        if self.width == 0 || self.height == 0 {
            return Err(MediaError::InvalidInput(
                "frame dimensions must be non-zero".into(),
            ));
        }
        if let FrameData::Video(video) = &self.data {
            if video.geometry.display_size() != [self.width, self.height] {
                return Err(MediaError::InvalidInput(
                    "Invalid decoded video dimensions".into(),
                ));
            }
            return Ok(());
        }
        let expected_len = usize::try_from(self.width)
            .ok()
            .and_then(|width| {
                usize::try_from(self.height)
                    .ok()
                    .and_then(|height| width.checked_mul(height))
            })
            .and_then(|pixels| pixels.checked_mul(4))
            .ok_or_else(|| MediaError::InvalidInput("frame size overflow".into()))?;
        if self.byte_len() != expected_len {
            return Err(MediaError::InvalidInput(format!(
                "frame has {} bytes but {} were expected",
                self.byte_len(),
                expected_len
            )));
        }
        Ok(())
    }

    fn byte_len(&self) -> usize {
        match &self.data {
            FrameData::Rgba(bytes) => bytes.len(),
            FrameData::Video(frame) => frame.byte_len(),
        }
    }
}

pub(crate) const RASTER_CACHE_BYTES: usize = 128 * 1024 * 1024;

struct CachedFrame {
    frame: Arc<VisualFrame>,
    last_used: u64,
}

pub(crate) struct FrameCache<K> {
    frames: HashMap<Arc<K>, CachedFrame>,
    recency: BTreeMap<u64, Arc<K>>,
    resident_bytes: usize,
    clock: u64,
}

impl<K: Eq + Hash> FrameCache<K> {
    pub(crate) fn new() -> Self {
        Self {
            frames: HashMap::new(),
            recency: BTreeMap::new(),
            resident_bytes: 0,
            clock: 0,
        }
    }

    fn next_tick(&mut self) -> u64 {
        if self.clock == u64::MAX {
            self.recency = std::mem::take(&mut self.recency)
                .into_values()
                .enumerate()
                .map(|(index, key)| {
                    let tick = index as u64;
                    self.frames.get_mut(&key).expect("cached frame").last_used = tick;
                    (tick, key)
                })
                .collect();
            self.clock = self.recency.len() as u64;
        }
        self.clock += 1;
        self.clock
    }

    fn make_room(&mut self, bytes: usize) -> bool {
        let Some(available) = RASTER_CACHE_BYTES.checked_sub(bytes) else {
            return false;
        };
        let mut remaining = self.resident_bytes;
        let mut evictions = Vec::new();
        // A live graph pins its exact pixel version, not all versions from the
        // same source. Never discard that identity to admit an unrelated raster.
        for (&tick, key) in &self.recency {
            if remaining <= available {
                break;
            }
            let cached = &self.frames[key];
            if Arc::strong_count(&cached.frame) == 1 {
                remaining -= cached.frame.byte_len();
                evictions.push(tick);
            }
        }
        for tick in evictions {
            let key = self.recency.remove(&tick).expect("cached recency");
            self.frames.remove(&key);
        }
        self.resident_bytes = remaining;
        remaining <= available
    }

    pub(crate) fn get_or_render<E>(
        &mut self,
        key: K,
        render: impl FnOnce(&K) -> Result<Arc<VisualFrame>, E>,
    ) -> Result<Arc<VisualFrame>, E> {
        let tick = self.next_tick();
        if let Some(cached) = self.frames.get_mut(&key) {
            let key = self
                .recency
                .remove(&cached.last_used)
                .expect("cached recency");
            cached.last_used = tick;
            self.recency.insert(tick, key);
            return Ok(cached.frame.clone());
        }
        let frame = render(&key)?;
        let bytes = frame.byte_len();
        // A result larger than the budget, or competing with pinned results,
        // remains usable by its caller without expanding cache retention.
        if !self.make_room(bytes) {
            return Ok(frame);
        }
        let key = Arc::new(key);
        self.frames.insert(
            key.clone(),
            CachedFrame {
                frame: frame.clone(),
                last_used: tick,
            },
        );
        self.recency.insert(tick, key);
        self.resident_bytes += bytes;
        Ok(frame)
    }
}

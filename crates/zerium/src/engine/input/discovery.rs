//! Cached GStreamer stream discovery shared by audio and video readers.
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

use gst::prelude::*;
use gstreamer as gst;
use gstreamer_pbutils::{
    Discoverer, DiscovererInfo, DiscovererResult, prelude::DiscovererStreamInfoExt,
};
use zerium_core::{
    media::{MediaKind, MediaMetadata, MediaRevision, MediaTarget},
    time::{FrameRate, Time},
};

use crate::engine::input::{
    MediaError, configure_decode_source, configure_video_decoders, file_uri, initialize_gstreamer,
    read_file_revision,
};

pub(super) fn probe_streams(
    path: &Path,
    target: MediaTarget,
) -> Result<Option<MediaMetadata>, MediaError> {
    let info = discover(path)?;
    let kind = match target {
        MediaTarget::Visual => {
            let Some(video) = info
                .video_streams()
                .into_iter()
                .find(|video| !video.is_image())
            else {
                return Ok(None);
            };
            let rate = video.framerate();
            let frame_rate = u32::try_from(rate.numer())
                .ok()
                .zip(u32::try_from(rate.denom()).ok())
                .and_then(|(numerator, denominator)| FrameRate::new(numerator, denominator));
            let duration = duration(&info)?;
            MediaKind::Video {
                width: video.width(),
                height: video.height(),
                codec: video.caps().and_then(|caps| {
                    caps.structure(0)
                        .map(|structure| structure.name().to_string())
                }),
                frame_rate,
                // Discoverer can report 0/1 for variable-rate video and has no
                // exact frame count. Preserve unknown cadence instead of failing
                // discovery or inventing a constant frame rate.
                frame_count: frame_rate
                    .map(|rate| duration.frames(rate).ceil().clamp(1., u64::MAX as f64) as u64),
            }
        }
        MediaTarget::Audio => {
            let Some(audio) = info.audio_streams().into_iter().next() else {
                return Ok(None);
            };
            MediaKind::Audio {
                channels: Some(audio.channels()).filter(|channels| *channels > 0),
                sample_rate: Some(audio.sample_rate()).filter(|rate| *rate > 0),
            }
        }
    };
    Ok(Some(MediaMetadata {
        duration: duration(&info)?,
        kind,
    }))
}

const DISCOVERY_CACHE_ENTRIES: usize = 128;

type Discovery = Arc<OnceLock<Result<DiscovererInfo, MediaError>>>;

struct CachedDiscovery {
    path: PathBuf,
    revision: MediaRevision,
    discovery: Discovery,
}

fn discover(path: &Path) -> Result<DiscovererInfo, MediaError> {
    initialize_gstreamer().map_err(|error| MediaError::External(error.to_string()))?;
    let path =
        std::fs::canonicalize(path).map_err(|error| MediaError::External(error.to_string()))?;
    let revision =
        read_file_revision(&path).map_err(|error| MediaError::External(error.to_string()))?;
    static CACHE: OnceLock<Mutex<VecDeque<CachedDiscovery>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Mutex::default);
    let discovery = {
        let mut cache = cache.lock().unwrap_or_else(|error| error.into_inner());
        let previous = cache
            .iter()
            .position(|entry| entry.path == path)
            .and_then(|index| cache.remove(index))
            .filter(|entry| entry.revision == revision);
        let discovery = previous.map_or_else(|| Arc::new(OnceLock::new()), |entry| entry.discovery);
        cache.push_back(CachedDiscovery {
            path: path.clone(),
            revision,
            discovery: discovery.clone(),
        });
        if cache.len() > DISCOVERY_CACHE_ENTRIES {
            cache.pop_front();
        }
        discovery
    };
    // Concurrent audio/video requests share one discovery without holding the
    // cache lock while GStreamer opens and prerolls the file.
    let result = discovery.get_or_init(|| {
        let started = Instant::now();
        let discoverer = Discoverer::new(gst::ClockTime::from_seconds(10))
            .map_err(|error| MediaError::External(error.to_string()))?;
        discoverer.connect_source_setup(|_, source| {
            // Discoverer owns the uridecodebin containing this URI source.
            // Metadata probing must not initialize a separate hardware decoder.
            if let Some(bin) = source
                .parent()
                .and_then(|parent| parent.downcast::<gst::Bin>().ok())
            {
                configure_decode_source(bin.upcast_ref(), false);
                configure_video_decoders(&bin);
            }
        });
        let info = discoverer
            .discover_uri(file_uri(&path)?.as_str())
            .map_err(|error| MediaError::External(error.to_string()))?;
        if info.result() != DiscovererResult::Ok {
            return Err(MediaError::External(format!(
                "Failed to discover '{}': {:?}",
                path.display(),
                info.result()
            )));
        }
        log::info!(
            "Media discovery completed in {:?}: {}",
            started.elapsed(),
            path.display()
        );
        Ok(info)
    });
    match result {
        Ok(info) => Ok(info.clone()),
        Err(error) => {
            // Retry transient failures on the next request, even if unchanged.
            cache
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .retain(|entry| !Arc::ptr_eq(&entry.discovery, &discovery));
            Err(error.clone())
        }
    }
}

fn duration(info: &gstreamer_pbutils::DiscovererInfo) -> Result<Time, MediaError> {
    info.duration()
        .filter(|duration| !duration.is_zero())
        .map(|duration| Time::from(Duration::from_nanos(duration.nseconds())))
        .ok_or_else(|| MediaError::External("Failed to get media duration".into()))
}

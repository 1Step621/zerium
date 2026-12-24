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
    Discoverer, DiscovererAudioInfo, DiscovererInfo, DiscovererResult, DiscovererVideoInfo,
    prelude::DiscovererStreamInfoExt,
};
use zerium_core::{
    media::{MediaKind, MediaMetadata, MediaRevision, MediaTarget},
    time::{FrameRate, Time},
};

use crate::engine::input::{
    MediaError, configure_decode_source, configure_video_decoders, file_uri, initialize_gstreamer,
    read_file_revision,
    stream_selection::{Selected, StreamId, StreamSelection},
    visual::VideoLayout,
};

#[derive(Clone)]
pub(super) struct VideoStream {
    pub layout: VideoLayout,
    pub id: StreamId,
}

#[derive(Clone)]
struct Streams {
    // A malformed video layout must not prevent importing the audio track.
    video: Option<Result<VideoTrack, MediaError>>,
    audio: Option<Selected<DiscovererAudioInfo>>,
    duration: Time,
}

#[derive(Clone)]
struct VideoTrack {
    stream: VideoStream,
    kind: MediaKind,
}

impl VideoTrack {
    fn new(selected: Selected<DiscovererVideoInfo>, duration: Time) -> Result<Self, MediaError> {
        let video = selected.info;
        let layout = VideoLayout::new(&video)?;
        let [width, height] = layout.geometry.display_size();
        let rate = video.framerate();
        let frame_rate = u32::try_from(rate.numer())
            .ok()
            .zip(u32::try_from(rate.denom()).ok())
            .and_then(|(numerator, denominator)| FrameRate::new(numerator, denominator));

        let kind = MediaKind::Video {
            width,
            height,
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
        };
        Ok(Self {
            stream: VideoStream {
                layout,
                id: selected.id,
            },
            kind,
        })
    }
}

pub(super) fn video_stream(path: &Path) -> Result<VideoStream, MediaError> {
    discover(path)?
        .video
        .transpose()?
        .map(|video| video.stream)
        .ok_or_else(|| MediaError::InvalidInput("Missing video stream".into()))
}

pub(super) fn audio_stream_id(path: &Path) -> Result<StreamId, MediaError> {
    discover(path)?
        .audio
        .map(|audio| audio.id)
        .ok_or_else(|| MediaError::InvalidInput("Missing audio stream".into()))
}

pub(super) fn probe_streams(
    path: &Path,
    target: MediaTarget,
) -> Result<Option<MediaMetadata>, MediaError> {
    let Streams {
        video,
        audio,
        duration,
    } = discover(path)?;
    let kind = match target {
        MediaTarget::Visual => video.transpose()?.map(|video| video.kind),
        MediaTarget::Audio => audio.map(|track| MediaKind::Audio {
            channels: Some(track.info.channels()).filter(|channels| *channels > 0),
            sample_rate: Some(track.info.sample_rate()).filter(|rate| *rate > 0),
        }),
    };
    Ok(kind.map(|kind| MediaMetadata { duration, kind }))
}

const DISCOVERY_CACHE_ENTRIES: usize = 128;

type Discovery = Arc<OnceLock<Result<Streams, MediaError>>>;

struct CachedDiscovery {
    path: PathBuf,
    revision: MediaRevision,
    discovery: Discovery,
}

fn discover(path: &Path) -> Result<Streams, MediaError> {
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
        let preferences = StreamSelection::default();
        let observer = preferences.clone();
        discoverer.connect_source_setup(move |_, source| {
            // Discoverer owns the uridecodebin containing this URI source.
            // Metadata probing must not initialize a separate hardware decoder.
            if let Some(bin) = source
                .parent()
                .and_then(|parent| parent.downcast::<gst::Bin>().ok())
            {
                observer.observe(&bin);
                expose_metadata_tracks(&bin);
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
        let duration = duration(&info)?;
        Ok(Streams {
            video: preferences
                .preferred(info.video_streams(), |v| !v.is_image())
                .map(|track| VideoTrack::new(track, duration)),
            audio: preferences.preferred(info.audio_streams(), |_| true),
            duration,
        })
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

// Expose timed metadata (e.g. Sony rtmd) as-is. Looking for a decoder for
// these tracks can turn an otherwise successful discovery into MissingPlugins.
fn expose_metadata_tracks(bin: &gst::Bin) {
    if gst::glib::subclass::SignalId::lookup("autoplug-continue", bin.type_()).is_none() {
        return;
    }
    bin.connect("autoplug-continue", false, |values| {
        let caps = values[2].get::<gst::Caps>().expect("stream caps");
        let metadata = caps
            .structure(0)
            .is_some_and(|s| s.name().starts_with("meta/"));
        Some((!metadata).to_value())
    });
}

fn duration(info: &DiscovererInfo) -> Result<Time, MediaError> {
    info.duration()
        .filter(|duration| !duration.is_zero())
        .map(|duration| Time::from(Duration::from_nanos(duration.nseconds())))
        .ok_or_else(|| MediaError::External("Failed to get media duration".into()))
}

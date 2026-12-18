//! Device discovery, decoder opening and prebuffering, outside the UI thread.
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};

use cpal::traits::{DeviceTrait as _, HostTrait as _};
use zerium_core::{
    project::AudioTimelineSnapshot,
    time::{Frame, Time},
};

use crate::engine::{
    input::AudioFormat,
    output::audio::{AudioPlaybackError, MIX_BLOCK_SAMPLE_FRAMES},
    processing::{
        CalculationPolicy,
        audio::{AudioTimelineGraph, PlaybackRate},
    },
};

const AUDIO_BUFFER_MILLIS: u64 = 200;

pub(super) struct AudioPreparation {
    handle: Option<thread::JoinHandle<Result<Option<PreparedAudio>, AudioPlaybackError>>>,
    stop: Arc<AtomicBool>,
}

pub(super) struct PreparedAudio {
    pub(super) rate: PlaybackRate,
    pub(super) device: cpal::Device,
    pub(super) supported: cpal::SupportedStreamConfig,
    pub(super) graph: AudioTimelineGraph,
    pub(super) producer: rtrb::Producer<f32>,
    pub(super) consumer: rtrb::Consumer<f32>,
    pub(super) start_sample_frame: Frame,
    pub(super) render_cursor: Frame,
}

fn prepare_audio(
    timeline: AudioTimelineSnapshot,
    start_time: Time,
    rate: PlaybackRate,
    stop: &AtomicBool,
) -> Result<Option<PreparedAudio>, AudioPlaybackError> {
    if stop.load(Ordering::Acquire) {
        return Ok(None);
    }
    if timeline.sources().is_empty() {
        return Ok(None);
    }
    let host = cpal::default_host();
    let device = host
        .default_output_device()
        .ok_or(AudioPlaybackError::DeviceUnavailable)?;
    let supported = device.default_output_config().map_err(|error| {
        AudioPlaybackError::Failed(format!("Failed to get audio output configuration: {error}"))
    })?;
    let format = AudioFormat {
        sample_rate: supported.sample_rate(),
        channels: supported.channels(),
    };
    let mut graph =
        AudioTimelineGraph::with_playback_rate(timeline, format, CalculationPolicy::Fallback, rate)
            .map_err(AudioPlaybackError::Timeline)?;
    if graph.is_empty() {
        return Ok(None);
    }
    let channels = usize::from(format.channels);
    let capacity = u64::from(format.sample_rate)
        .saturating_mul(channels as u64)
        .saturating_mul(AUDIO_BUFFER_MILLIS)
        .checked_div(1000)
        .and_then(|samples| usize::try_from(samples).ok())
        .unwrap_or(channels)
        .max(channels);
    let (mut producer, consumer) = rtrb::RingBuffer::<f32>::new(capacity);
    let start_sample_frame = Frame::new(
        (start_time.frames(format.frame_rate()) / f64::from(rate.multiplier())).floor() as i128,
    );
    let mut render_cursor = start_sample_frame;
    let mut prebuffered_frames = 0u64;
    let capacity_frames = (capacity / channels.max(1)) as u64;
    while prebuffered_frames.saturating_add(MIX_BLOCK_SAMPLE_FRAMES as u64) <= capacity_frames {
        if stop.load(Ordering::Acquire) {
            return Ok(None);
        }
        let block = graph
            .render(render_cursor, MIX_BLOCK_SAMPLE_FRAMES)
            .map_err(AudioPlaybackError::Timeline)?;
        if block.is_empty() {
            break;
        }
        for sample in block {
            producer.push(sample).map_err(|_| {
                AudioPlaybackError::Failed("Initial audio buffer is too small".to_owned())
            })?;
        }
        prebuffered_frames = prebuffered_frames.saturating_add(MIX_BLOCK_SAMPLE_FRAMES as u64);
        render_cursor = render_cursor.saturating_add(Frame::new(MIX_BLOCK_SAMPLE_FRAMES as u64));
    }

    if stop.load(Ordering::Acquire) {
        return Ok(None);
    }
    Ok(Some(PreparedAudio {
        rate,
        device,
        supported,
        graph,
        producer,
        consumer,
        start_sample_frame,
        render_cursor,
    }))
}

impl AudioPreparation {
    pub(super) fn is_finished(&self) -> bool {
        self.handle
            .as_ref()
            .is_none_or(thread::JoinHandle::is_finished)
    }

    pub(super) fn finish(&mut self) -> Result<Option<PreparedAudio>, AudioPlaybackError> {
        self.handle
            .take()
            .expect("preparation worker")
            .join()
            .unwrap_or_else(|_| {
                Err(AudioPlaybackError::Failed(
                    "Audio preparation panicked".to_owned(),
                ))
            })
    }

    pub(super) fn spawn(
        timeline: AudioTimelineSnapshot,
        start_time: Time,
        rate: PlaybackRate,
    ) -> Result<Self, AudioPlaybackError> {
        let stop = Arc::new(AtomicBool::new(false));
        let worker_stop = stop.clone();
        let handle = thread::Builder::new()
            .name("zerium-audio-prepare".to_owned())
            .spawn(move || prepare_audio(timeline, start_time, rate, &worker_stop))
            .map_err(|error| {
                AudioPlaybackError::Failed(format!("Failed to prepare audio: {error}"))
            })?;
        Ok(Self {
            handle: Some(handle),
            stop,
        })
    }
}

impl Drop for AudioPreparation {
    fn drop(&mut self) {
        // The worker releases its resources without blocking the UI thread.
        self.stop.store(true, Ordering::Release);
    }
}

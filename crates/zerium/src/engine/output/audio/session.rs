//! A device stream and its mixer form one playback session. Retired workers
//! keep only their completion state after the stream has been dropped.
use std::{
    sync::{Arc, Mutex},
    thread,
    time::Duration,
};

use cpal::traits::StreamTrait as _;
use zerium_core::{
    project::AudioTimelineSnapshot,
    time::{Frame, FrameRate, Time},
};

use crate::engine::{
    output::audio::{
        AudioPlaybackError, AudioPlaybackEvent, MIX_BLOCK_SAMPLE_FRAMES,
        output::{AudioOutputState, build_output_stream},
        preparation::PreparedAudio,
    },
    processing::audio::{AudioTimelineError, PlaybackRate},
};

pub(super) struct AudioPlaybackSession {
    worker: Option<AudioWorker>,
    output: Arc<AudioOutputState>,
    stream: cpal::Stream,
    start_sample_frame: Frame,
    sample_rate: FrameRate,
    rate: PlaybackRate,
    updates: Arc<Mutex<Option<AudioTimelineSnapshot>>>,
}

pub(super) type AudioWorker = thread::JoinHandle<Result<(), AudioTimelineError>>;

impl AudioPlaybackSession {
    pub(super) fn new(prepared: PreparedAudio) -> Result<Self, AudioPlaybackError> {
        let PreparedAudio {
            rate,
            device,
            supported,
            mut graph,
            mut producer,
            consumer,
            start_sample_frame,
            render_cursor,
        } = prepared;
        let updates = Arc::new(Mutex::new(None));
        let output = Arc::new(AudioOutputState::default());
        let stream = build_output_stream(&device, &supported, consumer, output.clone())?;
        let worker_output = output.clone();
        let worker_updates = updates.clone();
        let worker = thread::Builder::new()
            .name("zerium-audio-render".to_owned())
            .spawn(move || {
                let mut cursor = render_cursor;
                while !worker_output.is_stopped() {
                    let expected = start_sample_frame
                        .saturating_add(Frame::new(worker_output.played_sample_frames()));
                    if expected > cursor {
                        cursor = expected;
                    }
                    let update = worker_updates
                        .lock()
                        .unwrap_or_else(|error| error.into_inner())
                        .take();
                    if let Some(timeline) = update {
                        graph.update_timeline(timeline)?;
                    }
                    let mixed = graph.render(cursor, MIX_BLOCK_SAMPLE_FRAMES)?;
                    for sample in mixed {
                        let mut pending = sample;
                        loop {
                            match producer.push(pending) {
                                Ok(()) => break,
                                Err(rtrb::PushError::Full(returned)) => {
                                    pending = returned;
                                    if worker_output.is_stopped() {
                                        return Ok(());
                                    }
                                    thread::sleep(Duration::from_millis(1));
                                }
                            }
                        }
                    }
                    cursor = cursor.saturating_add(Frame::new(MIX_BLOCK_SAMPLE_FRAMES as u64));
                }
                Ok(())
            })
            .map_err(|error| {
                AudioPlaybackError::Failed(format!("Failed to start audio render thread: {error}"))
            })?;

        Ok(Self {
            stream,
            worker: Some(worker),
            output,
            start_sample_frame,
            sample_rate: FrameRate::new(supported.sample_rate(), 1)
                .expect("positive device sample rate"),
            rate,
            updates,
        })
    }

    pub(super) fn play(&self) -> Result<(), AudioPlaybackError> {
        self.stream.play().map_err(|error| {
            AudioPlaybackError::Failed(format!("Failed to start audio playback: {error}"))
        })
    }

    pub(super) fn has_stopped(&self) -> bool {
        self.output.is_stopped()
            || self
                .worker
                .as_ref()
                .is_none_or(thread::JoinHandle::is_finished)
    }

    pub(super) fn update_timeline(&self, timeline: AudioTimelineSnapshot) {
        *self
            .updates
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = Some(timeline);
    }

    pub(super) fn retire(mut self, events: &mut Vec<AudioPlaybackEvent>) -> AudioWorker {
        self.output.request_stop();
        if let Some(error) = self.output.take_device_error() {
            events.push(AudioPlaybackEvent::DeviceFailed(error));
        }
        self.worker.take().expect("active mixer worker")
    }

    pub(super) fn playhead_time(&self) -> Option<Time> {
        if self.has_stopped() {
            return None;
        }
        let frame = self
            .start_sample_frame
            .saturating_add(Frame::new(self.output.played_sample_frames()));
        Some(Time::from_frame(frame, self.sample_rate) * f64::from(self.rate.multiplier()))
    }

    pub(super) fn levels(&self) -> [f32; 2] {
        if self.has_stopped() {
            [0.; 2]
        } else {
            self.output.levels()
        }
    }
}

impl Drop for AudioPlaybackSession {
    fn drop(&mut self) {
        // A window can close without explicitly retiring its audio session.
        self.output.request_stop();
    }
}

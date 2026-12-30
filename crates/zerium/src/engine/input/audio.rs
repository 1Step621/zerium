//! Audio streams, decoding, resampling, and playback-speed conversion.

use std::collections::VecDeque;

use gst::prelude::*;
use gstreamer as gst;
use zerium_core::{
    media::{MediaAsset, MediaKind},
    time::{Frame, FrameRate, Time},
};

use crate::engine::{
    initialize_gstreamer,
    input::{DecodePipeline, MediaError, MediaReader, decode::presentation_time, file_uri},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct AudioFormat {
    pub(crate) sample_rate: u32,
    pub(crate) channels: u16,
}

impl AudioFormat {
    pub(crate) fn frame_rate(self) -> FrameRate {
        FrameRate::new(self.sample_rate, 1).expect("positive audio sample rate")
    }
}

pub(crate) struct AudioDecodeSession {
    asset: MediaAsset,
    pipeline: Option<DecodePipeline>,
    format: AudioFormat,
    speed: f64,
    pitch: f64,
    pending: VecDeque<f32>,
    next_source_time: Option<Time>,
    output_cursor: Frame,
    finished: bool,
}

// SoundTouch limits both rate and tempo to 0.1–10 per element.
// Keep the residual in f64 until we assign the final factor to GStreamer.
fn take_factor(remaining: &mut f64) -> f32 {
    let factor = remaining.clamp(0.1, 10.);
    *remaining /= factor;
    factor as f32
}

impl AudioDecodeSession {
    pub(crate) fn open(asset: &MediaAsset, format: AudioFormat) -> Result<Self, MediaError> {
        if MediaReader::resolve(&asset.reader_id)? != MediaReader::Audio {
            return Err(MediaError::Unsupported(
                "This media reader does not support audio decoding".into(),
            ));
        }
        if !matches!(asset.kind, MediaKind::Audio { .. }) {
            return Err(MediaError::InvalidInput(
                "Audio reader requires audio media".into(),
            ));
        }
        if format.sample_rate == 0 || format.channels == 0 {
            return Err(MediaError::InvalidInput("Invalid audio format".into()));
        }
        initialize_gstreamer().map_err(|error| MediaError::External(error.to_string()))?;
        Ok(Self {
            asset: asset.clone(),
            pipeline: None,
            format,
            speed: 1.,
            pitch: 1.,
            pending: VecDeque::new(),
            next_source_time: None,
            output_cursor: Frame::ZERO,
            finished: false,
        })
    }

    pub(crate) fn asset(&self) -> &MediaAsset {
        &self.asset
    }

    pub(crate) fn format(&self) -> AudioFormat {
        self.format
    }

    fn configure(&mut self) -> Result<(), MediaError> {
        if self.pipeline.is_some() {
            return Ok(());
        }
        let format = self.format;
        let pipeline = DecodePipeline::new();
        let source = gst::ElementFactory::make("uridecodebin")
            .property("uri", file_uri(&self.asset.path)?.as_str())
            .property("expose-all-streams", false)
            .property("caps", gst::Caps::builder("audio/x-raw").build())
            .build()
            .map_err(|error| MediaError::External(error.to_string()))?;
        let convert = gst::ElementFactory::make("audioconvert")
            .build()
            .map_err(|error| MediaError::External(error.to_string()))?;
        let resample = gst::ElementFactory::make("audioresample")
            .build()
            .map_err(|error| MediaError::External(error.to_string()))?;
        let caps = gst::Caps::builder("audio/x-raw")
            .field("format", "F32LE")
            .field("layout", "interleaved")
            .field(
                "rate",
                i32::try_from(format.sample_rate)
                    .map_err(|error| MediaError::External(error.to_string()))?,
            )
            .field("channels", i32::from(format.channels))
            .build();
        let mut chain = vec![convert, resample];
        let mut rate = self.pitch;
        let mut tempo = self.speed / self.pitch;
        while rate as f32 != 1. || tempo as f32 != 1. {
            chain.push(
                gst::ElementFactory::make("pitch")
                    .property("tempo", take_factor(&mut tempo))
                    .property("rate", take_factor(&mut rate))
                    .build()
                    .map_err(|error| MediaError::External(error.to_string()))?,
            );
        }
        pipeline.sink.set_caps(Some(&caps));
        pipeline
            .pipeline
            .add(&source)
            .map_err(|error| MediaError::External(error.to_string()))?;
        for element in &chain {
            pipeline
                .pipeline
                .add(element)
                .map_err(|error| MediaError::External(error.to_string()))?;
        }
        pipeline
            .pipeline
            .add(&pipeline.sink)
            .map_err(|error| MediaError::External(error.to_string()))?;
        gst::Element::link_many(&chain).map_err(|error| MediaError::External(error.to_string()))?;
        chain
            .last()
            .unwrap()
            .link(&pipeline.sink)
            .map_err(|error| MediaError::External(error.to_string()))?;
        let sink_pad = chain[0].static_pad("sink").unwrap();
        let id = super::discovery::audio_stream_id(&self.asset.path)?;
        source.connect_pad_added(move |_, pad| {
            if !sink_pad.is_linked()
                && id.matches(pad)
                && pad.current_caps().is_some_and(|caps| {
                    caps.structure(0)
                        .is_some_and(|structure| structure.name() == "audio/x-raw")
                })
            {
                let _ = pad.link(&sink_pad);
            }
        });
        pipeline
            .pipeline
            .set_state(gst::State::Paused)
            .map_err(|error| MediaError::External(error.to_string()))?;
        if pipeline.pull(true, None)?.is_none() {
            if self.speed <= 1. {
                return Err(MediaError::External("Audio contains no samples".into()));
            }
            // A short source can end before SoundTouch emits its first sample.
            self.finished = true;
        }
        self.pipeline = Some(pipeline);
        Ok(())
    }

    fn seek(&mut self, source_time: Time) -> Result<(), MediaError> {
        let pipeline = self.pipeline.as_ref().unwrap();
        pipeline
            .pipeline
            .set_state(gst::State::Paused)
            .map_err(|error| MediaError::External(error.to_string()))?;
        // A short history improves the time stretcher's output after a seek.
        let warmup = if self.speed == 1. && self.pitch == 1. {
            Time::ZERO
        } else {
            Time::new(0.1).expect("finite decoder warmup")
        };
        let start = (source_time - warmup).max(Time::ZERO);
        // pitch maps downstream seek times back into source time.
        let position = gst::ClockTime::from_nseconds(
            (start / self.speed)
                .to_duration()
                .ok_or_else(|| MediaError::InvalidInput("Audio seek is out of range".into()))?
                .as_nanos()
                .min(u128::from(u64::MAX)) as u64,
        );
        pipeline
            .pipeline
            .seek_simple(gst::SeekFlags::FLUSH | gst::SeekFlags::ACCURATE, position)
            .map_err(|error| MediaError::External(error.to_string()))?;
        self.pending.clear();
        self.output_cursor = (source_time / self.speed).nearest_frame(self.format.frame_rate());
        self.finished = false;
        pipeline
            .pipeline
            .set_state(gst::State::Playing)
            .map_err(|error| MediaError::External(error.to_string()))?;
        Ok(())
    }

    fn append_sample(&mut self, sample: &gst::Sample) -> Result<(), MediaError> {
        let format = self.format;
        let caps = sample
            .caps()
            .and_then(|caps| caps.structure(0))
            .ok_or_else(|| MediaError::External("Audio sample has no format".into()))?;
        if caps.get::<String>("format").ok().as_deref() != Some("F32LE")
            || caps.get::<String>("layout").ok().as_deref() != Some("interleaved")
            || caps.get::<i32>("rate").ok() != Some(format.sample_rate as i32)
            || caps.get::<i32>("channels").ok() != Some(i32::from(format.channels))
        {
            return Err(MediaError::External(
                "Unexpected audio output format".into(),
            ));
        }
        let buffer = sample
            .buffer()
            .ok_or_else(|| MediaError::External("Audio sample has no buffer".into()))?;
        let mapped = buffer
            .map_readable()
            .map_err(|error| MediaError::External(error.to_string()))?;
        let channels = usize::from(format.channels);
        if !mapped.size().is_multiple_of(channels * 4) {
            return Err(MediaError::External("Invalid audio sample buffer".into()));
        }
        let start = presentation_time(sample, buffer).map_or(self.output_cursor, |time| {
            time.nearest_frame(format.frame_rate())
        });
        let frames = mapped.size() / (channels * 4);
        let skip = usize::try_from((self.output_cursor - start).max(Frame::ZERO).get())
            .unwrap_or(usize::MAX)
            .min(frames);
        self.pending.extend(
            mapped
                .as_slice()
                .as_chunks::<4>()
                .0
                .iter()
                .skip(skip * channels)
                .map(|sample| f32::from_le_bytes(*sample)),
        );
        self.output_cursor = self
            .output_cursor
            .max(start.saturating_add(Frame::new(frames as u64)));
        Ok(())
    }

    /// Configure output speed and pitch independently. Seeking uses source time.
    pub(crate) fn set_playback_rate(&mut self, speed: f64, pitch: f64) -> Result<(), MediaError> {
        let tempo = speed / pitch;
        if !pitch.is_finite() || pitch <= 0. || !tempo.is_finite() || tempo <= 0. {
            return Err(MediaError::InvalidInput(
                "Invalid audio playback rate".into(),
            ));
        }
        if (self.speed, self.pitch) != (speed, pitch) {
            self.pipeline = None;
            self.pending.clear();
            self.next_source_time = None;
            self.finished = false;
            self.speed = speed;
            self.pitch = pitch;
        }
        Ok(())
    }

    /// Decode interleaved samples at the configured rate. A short block indicates EOF.
    pub(crate) fn decode_sample_frames(
        &mut self,
        start_time: Time,
        sample_frames: usize,
    ) -> Result<Vec<f32>, MediaError> {
        if start_time < Time::ZERO || sample_frames == 0 {
            return Err(MediaError::InvalidInput(
                "Invalid audio sample request".into(),
            ));
        }
        if start_time >= self.asset.duration {
            return Ok(Vec::new());
        }
        self.configure()?;
        if self.finished && self.next_source_time.is_none() {
            return Ok(Vec::new());
        }
        let format = self.format;
        // Ignore rounding noise, but a one-sample repeat or skip is a real seek.
        let tolerance = Time::from_frame(Frame::ONE, format.frame_rate()) * (self.speed * 0.5);
        if self
            .next_source_time
            .is_none_or(|next| (next - start_time).abs() >= tolerance)
        {
            self.seek(start_time)?;
        }
        let channels = usize::from(format.channels);
        let requested = sample_frames
            .checked_mul(channels)
            .ok_or_else(|| MediaError::InvalidInput("Audio block is too large".into()))?;
        while self.pending.len() < requested && !self.finished {
            let pipeline = self.pipeline.as_ref().unwrap();
            match pipeline.pull(false, None)? {
                Some(sample) => self.append_sample(&sample)?,
                None => self.finished = true,
            }
        }
        let count = requested.min(self.pending.len());
        let samples = self.pending.drain(..count).collect::<Vec<_>>();
        self.next_source_time = Some(
            start_time
                + Time::from_frame(Frame::new((count / channels) as u64), format.frame_rate())
                    * self.speed,
        );
        Ok(samples)
    }
}

//! Encoded media streams and container output for rendered exports.
use zerium_core::time::FrameRate;
mod codecs;
mod mp4;

use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

use gst::prelude::*;
use gstreamer as gst;
use gstreamer_app::{AppSrc, AppSrcCallbacks};
use zerium_core::project::{AudioCodec, ExportContainer};

use crate::engine::{
    GstreamerPipeline, initialize_gstreamer,
    input::AudioFormat,
    output::{EncodingError, EncodingSettings, VideoEncoderFrame, VideoEncoderInput},
};

const INPUT_QUEUE_BUFFERS: u64 = 3;
const WAIT_TIMEOUT: Duration = Duration::from_secs(60);

struct AudioInput {
    source: AppSrc,
    format: AudioFormat,
    next_sample: u64,
}

impl AudioInput {
    fn attach(
        pipeline: &GstreamerPipeline,
        mux: &gst::Element,
        format: AudioFormat,
        settings: EncodingSettings,
    ) -> Result<Self, EncodingError> {
        if format.sample_rate == 0 || format.channels == 0 || format.channels > 16 {
            return Err(EncodingError::InvalidAudioFormat);
        }
        let caps = gstreamer_audio::AudioInfo::builder(
            gstreamer_audio::AudioFormat::F32le,
            format.sample_rate,
            u32::from(format.channels),
        )
        .build()
        .and_then(|info| info.to_caps())
        .map_err(|error| EncodingError::Backend(error.to_string()))?;
        let source = app_source(&caps);
        let convert = gst::ElementFactory::make("audioconvert")
            .build()
            .map_err(|error| EncodingError::Backend(error.to_string()))?;
        let encoder = codecs::audio_encoder(settings)?;
        let parse = codecs::audio_parser(settings.audio_codec)?;
        let queue = encoded_queue()?;
        let elements = [source.upcast_ref(), &convert, &encoder, &parse, &queue];
        pipeline
            .add_many(elements)
            .map_err(|error| EncodingError::Backend(error.to_string()))?;
        gst::Element::link_many(elements)
            .map_err(|error| EncodingError::Backend(error.to_string()))?;
        queue
            .link(mux)
            .map_err(|error| EncodingError::Backend(error.to_string()))?;
        Ok(Self {
            source,
            format,
            next_sample: 0,
        })
    }
}

pub(crate) struct MediaWriter<'a> {
    pipeline: GstreamerPipeline,
    bus: gst::Bus,
    video: AppSrc,
    audio: Option<AudioInput>,
    frame_rate: FrameRate,
    encoding: VideoEncoderInput,
    finalize_aac: bool,
    cancelled: &'a AtomicBool,
    path: PathBuf,
}

impl<'a> MediaWriter<'a> {
    pub(crate) fn create(
        path: &Path,
        settings: EncodingSettings,
        encoding: VideoEncoderInput,
        cancelled: &'a AtomicBool,
    ) -> Result<Self, EncodingError> {
        initialize_gstreamer().map_err(|error| EncodingError::Backend(error.to_string()))?;
        settings.output.validate()?;
        let (caps, video_chain) = codecs::video_chain(settings, encoding)?;
        let pipeline = GstreamerPipeline::new(gst::Pipeline::new());
        let mux = gst::ElementFactory::make(match settings.container {
            ExportContainer::Mp4 => "mp4mux",
            ExportContainer::Matroska => "matroskamux",
            ExportContainer::Webm => "webmmux",
            ExportContainer::Gif => {
                return Err(EncodingError::UnsupportedContainer);
            }
        })
        .build()
        .map_err(|error| EncodingError::Backend(error.to_string()))?;
        let finalize_aac =
            settings.container == ExportContainer::Mp4 && settings.audio_codec == AudioCodec::Aac;
        if settings.container == ExportContainer::Mp4 {
            mux.set_property("faststart", true);
            if let Some(audio) = settings.audio {
                // Edit-list durations must represent each PCM sample exactly.
                mux.set_property("movie-timescale", audio.sample_rate);
            }
        }
        let sink = gst::ElementFactory::make("filesink")
            .property("location", path.to_str().ok_or(EncodingError::InvalidPath)?)
            .property("sync", false)
            .build()
            .map_err(|error| EncodingError::Backend(error.to_string()))?;
        pipeline
            .add_many([&mux, &sink])
            .map_err(|error| EncodingError::Backend(error.to_string()))?;
        mux.link(&sink)
            .map_err(|error| EncodingError::Backend(error.to_string()))?;

        let video = app_source(&caps);
        let queue = encoded_queue()?;
        let mut elements = vec![video.clone().upcast::<gst::Element>()];
        elements.extend(video_chain);
        elements.push(queue.clone());
        pipeline
            .add_many(&elements)
            .map_err(|error| EncodingError::Backend(error.to_string()))?;
        gst::Element::link_many(&elements)
            .map_err(|error| EncodingError::Backend(error.to_string()))?;
        queue
            .link(&mux)
            .map_err(|error| EncodingError::Backend(error.to_string()))?;

        let audio = settings
            .audio
            .map(|format| AudioInput::attach(&pipeline, &mux, format, settings))
            .transpose()?;
        let bus = pipeline.bus().expect("a pipeline always has a bus");
        let result = Self {
            pipeline,
            bus,
            video,
            audio,
            frame_rate: settings.frame_rate,
            encoding,
            finalize_aac,
            cancelled,
            path: path.to_owned(),
        };
        result.check_status()?;
        result
            .pipeline
            .set_state(gst::State::Playing)
            .map_err(|error| EncodingError::Backend(error.to_string()))?;
        Ok(result)
    }

    pub(crate) fn write_video(&mut self, frame: VideoEncoderFrame) -> Result<(), EncodingError> {
        let mut buffer = gst::Buffer::from_mut_slice(frame.data);
        let start = timestamp(
            frame.index,
            self.frame_rate.denominator(),
            self.frame_rate.numerator(),
        )?;
        let end = timestamp(
            frame
                .index
                .checked_add(1)
                .ok_or(EncodingError::TimestampOverflow { stream: "video" })?,
            self.frame_rate.denominator(),
            self.frame_rate.numerator(),
        )?;
        let buffer_ref = buffer.get_mut().ok_or(EncodingError::BufferNotWritable)?;
        buffer_ref.set_pts(start);
        if let VideoEncoderInput::Encoded = self.encoding {
            buffer_ref.set_dts(start);
            if !frame.keyframe {
                buffer_ref.set_flags(gst::BufferFlags::DELTA_UNIT);
            }
        }
        buffer_ref.set_duration(end - start);
        self.push(&self.video, buffer)
    }

    pub(crate) fn write_audio(&mut self, samples: &[f32]) -> Result<(), EncodingError> {
        if samples.is_empty() {
            return Ok(());
        }
        let audio = self.audio.as_ref().ok_or(EncodingError::NoAudioStream)?;
        if !samples
            .len()
            .is_multiple_of(usize::from(audio.format.channels))
        {
            return Err(EncodingError::IncompleteAudioFrame);
        }
        let frames = samples.len() / usize::from(audio.format.channels);
        let current_sample = audio.next_sample;
        let next_sample = current_sample
            .checked_add(frames as u64)
            .ok_or(EncodingError::TimestampOverflow { stream: "audio" })?;
        let start = timestamp(current_sample, 1, audio.format.sample_rate)?;
        let end = timestamp(next_sample, 1, audio.format.sample_rate)?;
        let mut buffer =
            gst::Buffer::from_mut_slice(bytemuck::cast_slice::<f32, u8>(samples).to_vec());
        let buffer_ref = buffer.get_mut().expect("a new buffer is writable");
        buffer_ref.set_pts(start);
        buffer_ref.set_duration(end - start);
        self.push(&audio.source, buffer)?;
        self.audio.as_mut().expect("audio exists").next_sample = next_sample;
        Ok(())
    }

    fn push(&self, source: &AppSrc, buffer: gst::Buffer) -> Result<(), EncodingError> {
        let deadline = Instant::now() + WAIT_TIMEOUT;
        loop {
            self.check_status()?;
            if source.current_level_buffers() < INPUT_QUEUE_BUFFERS {
                break;
            }
            if Instant::now() >= deadline {
                return Err(EncodingError::Timeout);
            }
            // Wake on need-data; keep a timeout for cancellation and pipeline errors.
            thread::park_timeout(Duration::from_millis(10));
        }
        source
            .push_buffer(buffer)
            .map_err(|error| EncodingError::Backend(error.to_string()))?;
        self.check_status()
    }

    fn check_status(&self) -> Result<(), EncodingError> {
        if self.cancelled.load(Ordering::Relaxed) {
            return Err(EncodingError::Cancelled);
        }
        while let Some(message) = self.bus.pop() {
            if let gst::MessageView::Error(error) = message.view() {
                return Err(EncodingError::Backend(error.error().to_string()));
            }
        }
        Ok(())
    }

    pub(crate) fn finish(self) -> Result<(), EncodingError> {
        self.check_status()?;
        self.video
            .end_of_stream()
            .map_err(|error| EncodingError::Backend(error.to_string()))?;
        if let Some(audio) = &self.audio {
            audio
                .source
                .end_of_stream()
                .map_err(|error| EncodingError::Backend(error.to_string()))?;
        }
        let deadline = Instant::now() + WAIT_TIMEOUT;
        loop {
            if self.cancelled.load(Ordering::Relaxed) {
                return Err(EncodingError::Cancelled);
            }
            if let Some(message) = self.bus.timed_pop(gst::ClockTime::from_mseconds(10)) {
                match message.view() {
                    gst::MessageView::Eos(..) => break,
                    gst::MessageView::Error(error) => {
                        return Err(EncodingError::Backend(error.error().to_string()));
                    }
                    _ => {}
                }
            }
            if Instant::now() >= deadline {
                return Err(EncodingError::Timeout);
            }
        }
        // Close filesink before editing the completed, unpublished file.
        self.pipeline
            .set_state(gst::State::Null)
            .map_err(|error| EncodingError::Backend(error.to_string()))?;
        if let Some(audio) = &self.audio
            && self.finalize_aac
        {
            if self.cancelled.load(Ordering::Relaxed) {
                return Err(EncodingError::Cancelled);
            }
            mp4::finalize_audio(&self.path, audio.format.sample_rate, audio.next_sample)?;
        }
        Ok(())
    }
}

fn app_source(caps: &gst::Caps) -> AppSrc {
    let producer = thread::current();
    AppSrc::builder()
        .callbacks(
            AppSrcCallbacks::builder()
                .need_data(move |_, _| producer.unpark())
                .build(),
        )
        .caps(caps)
        .format(gst::Format::Time)
        .max_buffers(INPUT_QUEUE_BUFFERS)
        .max_bytes(0)
        .block(false)
        .build()
}

fn encoded_queue() -> Result<gst::Element, EncodingError> {
    // Buffer compressed packets so audio codec delay cannot stall alternating
    // raw-video/audio submission. Limits apply to packets, not raw images.
    gst::ElementFactory::make("queue")
        .property("max-size-time", 1_000_000_000u64)
        .property("max-size-bytes", 8 * 1024 * 1024u32)
        .property("max-size-buffers", 0u32)
        .build()
        .map_err(|error| EncodingError::Backend(error.to_string()))
}

fn timestamp(
    index: u64,
    denominator: u32,
    numerator: u32,
) -> Result<gst::ClockTime, EncodingError> {
    let nanos = u128::from(index) * u128::from(denominator) * 1_000_000_000 / u128::from(numerator);
    let nanos = u64::try_from(nanos)
        .ok()
        .filter(|nanos| *nanos < u64::MAX)
        .ok_or(EncodingError::TimestampOverflow { stream: "output" })?;
    Ok(gst::ClockTime::from_nseconds(nanos))
}

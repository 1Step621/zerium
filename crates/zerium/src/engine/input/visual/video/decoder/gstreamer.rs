//! Persistent demuxing, H.264 parsing, and software video decoding.
use std::{
    sync::{Arc, atomic::AtomicBool},
    time::Duration,
};

use gst::prelude::*;
use gstreamer as gst;
use gstreamer_video as video;
use zerium_core::{
    media::MediaAsset,
    time::{Frame, FrameRate, Time},
};

use crate::engine::{
    initialize_gstreamer,
    input::{
        DecodePipeline, DecodedFrame, MediaError, VideoFrame, VisualFrame, configure_decode_source,
        configure_video_decoders, decode::presentation_time, discovery::VideoStream, file_uri,
    },
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum VideoInputMode {
    H264,
    Raw,
}

pub(super) struct VideoInput {
    pipeline: DecodePipeline,
    pub(super) orientation: video::VideoOrientationMethod,
}

impl VideoInput {
    pub(super) fn open(
        asset: &MediaAsset,
        stream: VideoStream,
        mode: VideoInputMode,
        cancelled: &AtomicBool,
    ) -> Result<Self, MediaError> {
        initialize_gstreamer().map_err(|error| MediaError::External(error.to_string()))?;
        let gpu = mode == VideoInputMode::H264;
        let pipeline = DecodePipeline::new();
        configure_video_decoders(pipeline.pipeline.upcast_ref());
        let uri = file_uri(&asset.path)?;
        let source = gst::ElementFactory::make("uridecodebin")
            .property("uri", uri.as_str())
            .property("expose-all-streams", false)
            .property(
                "caps",
                gst::Caps::builder(if gpu { "video/x-h264" } else { "video/x-raw" })
                    .any_features()
                    .build(),
            )
            .build()
            .map_err(|error| MediaError::External(error.to_string()))?;
        configure_decode_source(&source, gpu);
        let orientation = stream.layout.geometry.orientation;
        let [width, height] = stream.layout.geometry.plane_size;
        let mut chain: Vec<gst::Element> = Vec::new();
        let mut caps = gst::Caps::builder("video/x-raw").features([] as [&str; 0]);
        if gpu {
            // Encoded preroll frames are dependencies, even when their PTS is
            // before the requested segment. Dropping them here can remove the
            // seek's IDR and break every following reference picture. Select
            // the visible interval only after decoding in VideoDecodeSession.
            pipeline.sink.set_drop_out_of_segment(false);
            chain.push(
                gst::ElementFactory::make("h264parse")
                    // A new GPU decoder can start at a seeked IDR without ever
                    // receiving the stream's initial SPS/PPS. Make every IDR
                    // self-contained rather than relying on prior decoding.
                    .property("config-interval", -1i32)
                    .build()
                    .map_err(|error| MediaError::External(error.to_string()))?,
            );
            caps = gst::Caps::builder("video/x-h264")
                .features([] as [&str; 0])
                .field("stream-format", "byte-stream")
                .field("alignment", "au");
        } else {
            if stream.layout.interlaced {
                chain.push(
                    gst::ElementFactory::make("deinterlace")
                        .property_from_str("fields", "auto")
                        .build()
                        .map_err(|error| MediaError::External(error.to_string()))?,
                );
            }
            chain.push(
                gst::ElementFactory::make("videoconvertscale")
                    .property("add-borders", false)
                    .build()
                    .map_err(|error| MediaError::External(error.to_string()))?,
            );
            caps = caps
                .field(
                    "format",
                    gst::List::new([
                        "I420",
                        "I420_10LE",
                        "I420_12LE",
                        "Y42B",
                        "I422_10LE",
                        "I422_12LE",
                        "Y444",
                        "Y444_10LE",
                        "Y444_12LE",
                        "RGBA",
                    ]),
                )
                .field("width", width as i32)
                .field("height", height as i32)
                .field("pixel-aspect-ratio", gst::Fraction::new(1, 1));
        }
        pipeline.sink.set_caps(Some(&caps.build()));
        let alpha_sink = pipeline.sink.downgrade();
        chain.push(pipeline.sink.clone().upcast());
        pipeline
            .pipeline
            .add(&source)
            .map_err(|error| MediaError::External(error.to_string()))?;
        pipeline
            .pipeline
            .add_many(&chain)
            .map_err(|error| MediaError::External(error.to_string()))?;
        gst::Element::link_many(&chain).map_err(|error| MediaError::External(error.to_string()))?;
        let first = chain[0].downgrade();
        source.connect_pad_added(move |_, pad| {
            if !stream.id.matches(pad) {
                return;
            }
            if !gpu
                && pad
                    .current_caps()
                    .and_then(|caps| video::VideoInfo::from_caps(&caps).ok())
                    .is_some_and(|info| info.has_alpha())
                && let Some(sink) = alpha_sink.upgrade()
            {
                sink.set_caps(Some(
                    &gst::Caps::builder("video/x-raw")
                        .field("format", "RGBA")
                        .field("width", width as i32)
                        .field("height", height as i32)
                        .field("pixel-aspect-ratio", gst::Fraction::new(1, 1))
                        .build(),
                ));
            }
            if !pad.current_caps().is_some_and(|caps| {
                caps.structure(0).is_some_and(|s| {
                    if gpu {
                        s.name() == "video/x-h264"
                    } else {
                        s.name().starts_with("video/")
                    }
                })
            }) {
                return;
            }
            if let Some(sink_pad) = first.upgrade().and_then(|first| first.static_pad("sink"))
                && !sink_pad.is_linked()
            {
                let _ = pad.link(&sink_pad);
            }
        });
        pipeline
            .pipeline
            .set_state(gst::State::Paused)
            .map_err(|error| MediaError::External(error.to_string()))?;
        let sample = pipeline
            .pull(true, Some(cancelled))?
            .ok_or_else(|| MediaError::External("Video contains no frames".into()))?;
        if !gpu {
            Self::frame(sample, orientation)?;
        }
        pipeline
            .pipeline
            .set_state(gst::State::Playing)
            .map_err(|error| MediaError::External(error.to_string()))?;
        Ok(Self {
            pipeline,
            orientation,
        })
    }

    pub(super) fn read_sample(
        &self,
        cancelled: &AtomicBool,
    ) -> Result<Option<gst::Sample>, MediaError> {
        self.pipeline.pull(false, Some(cancelled))
    }

    pub(super) fn seek(&self, time: Time) -> Result<(), MediaError> {
        let time = time.to_duration().ok_or_else(|| {
            MediaError::InvalidInput("Video seek time must be nonnegative and representable".into())
        })?;
        self.pipeline
            .sink
            .seek_simple(
                gst::SeekFlags::FLUSH | gst::SeekFlags::KEY_UNIT | gst::SeekFlags::SNAP_BEFORE,
                gst::ClockTime::from_nseconds(
                    u64::try_from(time.as_nanos())
                        .map_err(|error| MediaError::External(error.to_string()))?,
                ),
            )
            .map_err(|error| MediaError::External(error.to_string()))
    }

    fn frame(
        sample: gst::Sample,
        orientation: video::VideoOrientationMethod,
    ) -> Result<DecodedFrame, MediaError> {
        let caps = sample
            .caps()
            .ok_or_else(|| MediaError::External("Video frame has no format".into()))?;
        let info = video::VideoInfo::from_caps(caps)
            .map_err(|error| MediaError::External(error.to_string()))?;
        let buffer = sample
            .buffer_owned()
            .ok_or_else(|| MediaError::External("Video frame has no buffer".into()))?;
        let presentation_time = presentation_time(&sample, &buffer).unwrap_or(Time::ZERO);
        let duration = buffer
            .duration()
            .map(|duration| Time::from(Duration::from_nanos(duration.nseconds())))
            .unwrap_or_else(|| {
                let fps = info.fps();
                let rate = u32::try_from(fps.numer())
                    .ok()
                    .zip(u32::try_from(fps.denom()).ok())
                    .and_then(|(numerator, denominator)| FrameRate::new(numerator, denominator))
                    .unwrap_or(FrameRate::FPS_30);
                Time::from_frame(Frame::ONE, rate)
            })
            .max(Time::from(Duration::from_nanos(1)));
        let frame = VisualFrame::video(VideoFrame::from_cpu(info, buffer, orientation)?);
        Ok(DecodedFrame {
            presentation_time,
            end_time: presentation_time + duration,
            frame: Arc::new(frame),
        })
    }

    pub(super) fn read_frame(
        &self,
        cancelled: &AtomicBool,
    ) -> Result<Option<DecodedFrame>, MediaError> {
        loop {
            let Some(sample) = self.read_sample(cancelled)? else {
                return Ok(None);
            };
            // Accurate seeks can leave a one-nanosecond boundary fragment of
            // the preceding frame. Do not cache it in place of the next frame.
            if sample.buffer().is_some_and(|buffer| {
                buffer
                    .duration()
                    .is_some_and(|duration| duration.nseconds() <= 1)
            }) {
                continue;
            }
            return Self::frame(sample, self.orientation).map(Some);
        }
    }
}

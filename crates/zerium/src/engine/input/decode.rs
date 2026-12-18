//! Shared GStreamer decoder setup and cancellable sample pulling.
use std::{
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

use gst::prelude::*;
use gstreamer as gst;
use gstreamer_app::AppSink;

use zerium_core::time::Time;

use crate::engine::input::{GstreamerPipeline, MediaError};

/// After a seek the segment maps buffer timestamps into source time.
pub(super) fn presentation_time(sample: &gst::Sample, buffer: &gst::BufferRef) -> Option<Time> {
    let pts = buffer.pts()?;
    let time = sample
        .segment()
        .and_then(|segment| segment.downcast_ref::<gst::ClockTime>())
        .and_then(|segment| segment.to_stream_time(pts))
        .unwrap_or(pts);
    Some(Time::from(Duration::from_nanos(time.nseconds())))
}

/// Keep demuxing and parsing in GStreamer; only the CPU route opens video decoders.
pub(super) fn configure_decode_source(source: &gst::Element, gpu: bool) {
    let Some(signal) = gst::glib::subclass::SignalId::lookup("autoplug-select", source.type_())
    else {
        return;
    };
    let result = gst::glib::EnumClass::with_type(signal.query().return_type().type_())
        .expect("autoplug-select returns an enum");
    source.connect("autoplug-select", false, move |values| {
        let factory = values[3]
            .get::<gst::ElementFactory>()
            .expect("decoder factory");
        let video_decoder = factory
            .has_type(gst::ElementFactoryType::DECODER | gst::ElementFactoryType::MEDIA_VIDEO);
        let skip = video_decoder && (gpu || factory.has_type(gst::ElementFactoryType::HARDWARE));
        result.to_value_by_nick(if skip { "skip" } else { "try" })
    });
}

/// Bound decoder concurrency during both metadata discovery and frame decoding.
pub(super) fn configure_video_decoders(bin: &gst::Bin) {
    bin.connect_deep_element_added(|_, _, element| {
        if element.factory().is_some_and(|factory| {
            factory
                .has_type(gst::ElementFactoryType::DECODER | gst::ElementFactoryType::MEDIA_VIDEO)
        }) && element.find_property("max-threads").is_some()
        {
            element.set_property("max-threads", 4i32);
        }
    });
}

pub(super) fn file_uri(path: &Path) -> Result<url::Url, MediaError> {
    // File stream IDs include a hash of the URI. Use the same canonical
    // path for discovery and decoding, including symlinked imports.
    let path = path
        .canonicalize()
        .map_err(|error| MediaError::External(error.to_string()))?;
    url::Url::from_file_path(path)
        .map_err(|_| MediaError::InvalidInput("Invalid media path".into()))
}

pub(super) struct DecodePipeline {
    pub(super) pipeline: GstreamerPipeline,
    pub(super) sink: AppSink,
}

impl DecodePipeline {
    pub(super) fn new() -> Self {
        Self {
            pipeline: GstreamerPipeline::new(gst::Pipeline::new()),
            sink: AppSink::builder()
                .sync(false)
                .max_buffers(2)
                .enable_last_sample(false)
                .wait_on_eos(false)
                .build(),
        }
    }

    pub(super) fn pull(
        &self,
        preroll: bool,
        cancelled: Option<&AtomicBool>,
    ) -> Result<Option<gst::Sample>, MediaError> {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            if cancelled.is_some_and(|cancelled| cancelled.load(Ordering::Relaxed)) {
                return Err(MediaError::Cancelled);
            }
            let wait = gst::ClockTime::from_mseconds(10);
            let sample = if preroll {
                self.sink.try_pull_preroll(wait)
            } else {
                self.sink.try_pull_sample(wait)
            };
            if sample.is_some() {
                return Ok(sample);
            }
            if let Some(bus) = self.pipeline.bus() {
                while let Some(message) = bus.pop() {
                    if let gst::MessageView::Error(error) = message.view() {
                        return Err(MediaError::External(error.error().to_string()));
                    }
                }
            }
            if self.sink.is_eos() {
                return Ok(None);
            }
            if Instant::now() >= deadline {
                return Err(MediaError::External(
                    "Timed out waiting for a media sample".into(),
                ));
            }
        }
    }
}

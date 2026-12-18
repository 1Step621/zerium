//! H.264 bitstream decoding into textures on the consumer's GPU device.
use std::{
    collections::BTreeMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};

use gpu_video::{OutputFrame, VideoDeviceExt, VideoTexture, WgpuTexturesDecoderH264};
use gstreamer as gst;
use gstreamer_video as video;
use zerium_core::time::{Frame, FrameRate, Time};

use crate::engine::{
    GpuContext,
    input::{
        DecodedFrame, FrameData, MediaError, VideoFrame, VisualFrame,
        visual::video::decoder::gstreamer::VideoInput, yuv_format,
    },
};

pub(super) struct GpuVideoDecoder {
    gpu: GpuContext,
    decoder: WgpuTexturesDecoderH264,
    frames: mpsc::Receiver<OutputFrame<VideoTexture>>,
    pending: BTreeMap<u64, SampleMetadata>,
    next_sample_id: u64,
    finished: bool,
}

struct SampleMetadata {
    presentation_time: Time,
    duration: Time,
    color: Option<video::VideoColorimetry>,
    chroma_site: video::VideoChromaSite,
}

impl GpuVideoDecoder {
    pub(super) fn new(gpu: &GpuContext) -> Result<Self, MediaError> {
        let _submission_guard = gpu.surface.as_ref().map(|surface| surface.submit_guard());
        if gpu.is_lost() {
            return Err(MediaError::External("GPU device was lost".into()));
        }
        let device = &gpu.device;
        let queue = &gpu.queue;
        let video = device
            .video()
            .map_err(|error| MediaError::External(error.to_string()))?;
        if video.decode_capabilities().h264.is_none() {
            return Err(MediaError::External(
                "GPU H.264 decoding is unavailable".into(),
            ));
        }
        let (sender, frames) = mpsc::channel();
        let decoder = video
            .create_wgpu_textures_decoder_h264(
                queue,
                gpu_video::parameters::DecoderParameters::default(),
                move |frame| {
                    // The library shares its callback thread with other GPU consumers.
                    let _ = sender.send(frame);
                },
            )
            .map_err(|error| MediaError::External(error.to_string()))?;
        Ok(Self {
            gpu: gpu.clone(),
            decoder,
            frames,
            pending: BTreeMap::new(),
            next_sample_id: 0,
            finished: false,
        })
    }

    pub(super) fn next(
        &mut self,
        input: &VideoInput,
        cancelled: &AtomicBool,
    ) -> Result<Option<DecodedFrame>, MediaError> {
        let gpu = self.gpu.clone();
        loop {
            if cancelled.load(Ordering::Relaxed) {
                return Err(MediaError::Cancelled);
            }
            if gpu.is_lost() {
                return Err(MediaError::External("GPU device was lost".into()));
            }
            match self.frames.try_recv() {
                Ok(frame) => {
                    if let Some(frame) = self.frame(frame)? {
                        return Ok(Some(frame));
                    }
                    continue;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    return Err(MediaError::External("GPU video decoder stopped".into()));
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
            if self.finished {
                return Ok(None);
            }
            let Some(sample) = input.read_sample(cancelled)? else {
                // Publish pictures retained for presentation-order reordering.
                let _submission_guard = gpu.surface.as_ref().map(|surface| surface.submit_guard());
                if gpu.is_lost() {
                    return Err(MediaError::External("GPU device was lost".into()));
                }
                self.decoder
                    .flush()
                    .map_err(|error| MediaError::External(error.to_string()))?;
                self.finished = true;
                continue;
            };
            self.decode_sample(sample)?;
        }
    }

    fn decode_sample(&mut self, sample: gst::Sample) -> Result<(), MediaError> {
        let gpu = self.gpu.clone();
        let buffer = sample
            .buffer()
            .ok_or_else(|| MediaError::External("Encoded video has no buffer".into()))?;
        let pts = buffer.pts().ok_or_else(|| {
            MediaError::External("Encoded video has no presentation timestamp".into())
        })?;
        // Preroll can precede the segment while remaining necessary for
        // decoding. Use the same source clock on both sides of its start;
        // to_stream_time() would reject preroll and fall back to a different
        // clock, breaking presentation order and metadata lookup.
        let presentation_time = sample
            .segment()
            .and_then(|segment| segment.downcast_ref::<gst::ClockTime>())
            .and_then(|segment| segment.to_stream_time_full(pts))
            .unwrap_or(gst::Signed::Positive(pts));
        let presentation_time = match presentation_time {
            gst::Signed::Positive(time) => Time::from(Duration::from_nanos(time.nseconds())),
            gst::Signed::Negative(time) => -Time::from(Duration::from_nanos(time.nseconds())),
        };
        let duration = buffer
            .duration()
            .map(|duration| Time::from(Duration::from_nanos(duration.nseconds())))
            .unwrap_or(Time::from_frame(Frame::ONE, FrameRate::FPS_30))
            .max(Time::from(Duration::from_nanos(1)));
        let caps = sample.caps().and_then(|caps| caps.structure(0));
        let color = caps
            .and_then(|caps| caps.get::<String>("colorimetry").ok())
            .map(|color| color.parse::<video::VideoColorimetry>())
            .transpose()
            .map_err(|error| MediaError::External(error.to_string()))?;
        let chroma_site = caps
            .and_then(|caps| caps.get::<String>("chroma-site").ok())
            .map(|site| site.parse::<video::VideoChromaSite>())
            .transpose()
            .map_err(|error| MediaError::External(error.to_string()))?
            .unwrap_or(video::VideoChromaSite::H_COSITED);
        // The decoder echoes this tag. It is an identity, independent of
        // source timestamps, which can repeat or be negative during preroll.
        let sample_id = self.next_sample_id;
        self.next_sample_id = sample_id
            .checked_add(1)
            .ok_or_else(|| MediaError::External("GPU video sample ID overflow".into()))?;
        self.pending.insert(
            sample_id,
            SampleMetadata {
                presentation_time,
                duration,
                color,
                chroma_site,
            },
        );
        if self.pending.len() > 64 {
            return Err(MediaError::External(
                "GPU decoder is not producing pictures".into(),
            ));
        }
        let bytes = buffer
            .map_readable()
            .map_err(|error| MediaError::External(error.to_string()))?;
        let _submission_guard = gpu.surface.as_ref().map(|surface| surface.submit_guard());
        if gpu.is_lost() {
            return Err(MediaError::External("GPU device was lost".into()));
        }
        self.decoder
            .decode(gpu_video::EncodedInputChunk {
                data: bytes.as_slice(),
                pts: Some(sample_id),
            })
            .map_err(|error| MediaError::External(error.to_string()))?;
        // h264parse supplies complete access units, including parameter sets after seeks.
        self.decoder
            .process_event(gpu_video::DecoderEvent::SignalFrameEnd)
            .map_err(|error| MediaError::External(error.to_string()))?;
        Ok(())
    }

    pub(super) fn seek(&mut self) -> Result<(), MediaError> {
        let _submission_guard = self
            .gpu
            .surface
            .as_ref()
            .map(|surface| surface.submit_guard());
        if self.gpu.is_lost() {
            return Err(MediaError::External("GPU device was lost".into()));
        }
        // Finish and discard the old presentation sequence before reading a new keyframe.
        // Keep the decoder's video session and surfaces allocated across seeks.
        self.decoder
            .flush()
            .map_err(|error| MediaError::External(error.to_string()))?;
        while self.frames.try_recv().is_ok() {}
        self.pending.clear();
        self.finished = false;
        self.decoder
            .process_event(gpu_video::DecoderEvent::SignalDataLoss)
            .map_err(|error| MediaError::External(error.to_string()))
    }

    fn frame(
        &mut self,
        output: OutputFrame<VideoTexture>,
    ) -> Result<Option<DecodedFrame>, MediaError> {
        let sample_id = output
            .metadata
            .pts
            .ok_or_else(|| MediaError::External("Decoded GPU frame has no sample ID".into()))?;
        let sample = self
            .pending
            .remove(&sample_id)
            .ok_or_else(|| MediaError::External("GPU frame has no input timing metadata".into()))?;
        // Frames before the media origin still supply codec references, but
        // cannot be presented. Discard their output only after decoding.
        if sample.presentation_time < Time::ZERO {
            return Ok(None);
        }
        let width = output.data.width();
        let height = output.data.height();
        let color = sample.color.unwrap_or_else(|| {
            let bt709 = output.metadata.color_space == gpu_video::parameters::ColorSpace::BT709;
            video::VideoColorimetry::new(
                if output.metadata.color_range == gpu_video::parameters::ColorRange::Full {
                    video::VideoColorRange::Range0_255
                } else {
                    video::VideoColorRange::Range16_235
                },
                if bt709 {
                    video::VideoColorMatrix::Bt709
                } else {
                    video::VideoColorMatrix::Bt601
                },
                video::VideoTransferFunction::Bt709,
                if bt709 {
                    video::VideoColorPrimaries::Bt709
                } else if height > 525 {
                    video::VideoColorPrimaries::Bt470bg
                } else {
                    video::VideoColorPrimaries::Smpte170m
                },
            )
        });
        let info = video::VideoInfo::builder(video::VideoFormat::Nv12, width, height)
            .chroma_site(sample.chroma_site)
            .colorimetry(&color)
            .build()
            .map_err(|error| MediaError::External(error.to_string()))?;
        let format = yuv_format(&info, [2, 2], 8)
            .ok_or_else(|| MediaError::External("Unsupported GPU video color metadata".into()))?;
        Ok(Some(DecodedFrame {
            presentation_time: sample.presentation_time,
            end_time: sample.presentation_time + sample.duration,
            frame: Arc::new(VisualFrame {
                width,
                height,
                data: FrameData::Video(Arc::new(VideoFrame::from_gpu(
                    info,
                    &self.gpu.device,
                    output.data,
                    format,
                ))),
            }),
        }))
    }
}

impl Drop for GpuVideoDecoder {
    fn drop(&mut self) {
        // gpu-video stages external semaphore waits on the consumer queue.
        // Discarded or unpresented pictures may never cause a render submission,
        // so consume those waits before releasing the decoder's semaphores.
        // Waiting for this submission also covers waits consumed by an earlier
        // render submission. The decoder and its queued frames remain alive here.
        let submission = self.gpu.queue.submit([]);
        if let Err(error) = self.gpu.device.poll(wgpu::PollType::Wait {
            submission_index: Some(submission),
            timeout: None,
        }) {
            log::error!("Failed to finish GPU video synchronization: {error}");
        }
    }
}

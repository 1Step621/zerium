//! Frozen timeline export across engine input, processing, and output stages.
mod error;
pub(crate) use error::ExportError;
pub(crate) mod controller;
use std::{
    collections::{HashMap, HashSet},
    ops::Range,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
};

use zerium_core::{
    media::MediaTarget,
    project::{ProjectResolution, TimelineSnapshot},
    time::{Frame, Time},
};

use crate::{
    app::storage::AtomicFileTransaction,
    engine::{
        GpuContext,
        input::{AudioFormat, FrameCache, FrameProducer, MediaReadings, WorkerAffinity},
        output::{
            EncodingSettings, VideoEncoderFrame, VideoEncoderInput,
            visual::{MediaWriter, VideoOutput, render_png},
        },
        processing::{
            CalculationPolicy,
            audio::AudioTimelineGraph,
            visual::{FrameStreamKey, RenderScene, RenderSession, RenderSize},
        },
    },
};

const EXPORT_PIPELINE_DEPTH: usize = 3;
const DECODE_PREFETCH_FRAMES: usize = 3;

/// Allocation failure also produces invalid handles. Capture the resulting
/// validation errors together, and report the original OOM before those errors.
fn gpu_operation<T>(
    gpu: &GpuContext,
    operation: impl FnOnce() -> Result<T, ExportError>,
) -> Result<T, ExportError> {
    let memory = gpu.device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
    let validation = gpu.device.push_error_scope(wgpu::ErrorFilter::Validation);
    let internal = gpu.device.push_error_scope(wgpu::ErrorFilter::Internal);
    let result = operation();
    let internal = pollster::block_on(internal.pop());
    let validation = pollster::block_on(validation.pop());
    let memory = pollster::block_on(memory.pop());
    if let Some(error) = memory.or(validation).or(internal) {
        log::error!("GPU export operation failed: {error:?}");
        return Err(match error {
            wgpu::Error::OutOfMemory { .. } => ExportError::GpuOutOfMemory,
            error => ExportError::Gpu(error),
        });
    }
    result
}

/// Output choices for one timeline export. The composition keeps its authored size.
#[derive(Clone)]
pub(crate) struct ExportTarget {
    pub(crate) path: PathBuf,
    pub(crate) resolution: ProjectResolution,
    /// Main timeline frames, with an exclusive end. Encoder indices start at zero.
    pub(crate) frames: Range<Frame>,
}

impl ExportTarget {
    fn frame_count(&self) -> u64 {
        (self.frames.end - self.frames.start).get().max(0) as u64
    }
}

enum ExportEvent {
    Frame(u64),
    Finished(Result<(), ExportError>),
}

pub(crate) enum ExportedFrame {
    Saved(PathBuf),
    Png(Vec<u8>),
}

enum WriterMessage {
    Frame(VideoEncoderFrame),
    Complete,
}

/// Export the captured scope at its playhead to an atomic file or PNG bytes.
pub(crate) fn export_frame(
    timeline: TimelineSnapshot,
    renderer: RenderSession,
    output: Option<PathBuf>,
) -> Result<ExportedFrame, ExportError> {
    let timeline = refresh_media(timeline, false)?;
    let mut scene = ExportFrames::default().evaluate(
        &timeline,
        Time::from_frame(timeline.playhead(), timeline.frame_rate()),
        RenderSize::from(timeline.resolution()),
        renderer.gpu(),
        &AtomicBool::new(false),
    )?;
    scene.background = [0.; 4];
    let png = render_png(&renderer, &scene)?;
    if let Some(path) = output {
        let transaction = AtomicFileTransaction::new(&path).map_err(|source| ExportError::Io {
            action: "create output temporary file",
            path: path.clone(),
            source,
        })?;
        transaction
            .write_all(&png)
            .map_err(|source| ExportError::Io {
                action: "write output",
                path: path.clone(),
                source,
            })?;
        transaction.commit().map_err(|source| ExportError::Io {
            action: "finalize output",
            path: path.clone(),
            source,
        })?;
        Ok(ExportedFrame::Saved(path))
    } else {
        Ok(ExportedFrame::Png(png))
    }
}

fn refresh_media(
    timeline: TimelineSnapshot,
    include_audio: bool,
) -> Result<TimelineSnapshot, ExportError> {
    let mut sources = timeline.media_dependencies();
    if !include_audio {
        sources.retain(|source| source.target != MediaTarget::Audio);
    }
    let files = MediaReadings::probe(sources, timeline.media_cache())?;
    Ok(timeline.with_media_files(&files))
}

/// Start an export worker and deliver its progress and terminal result on one channel.
fn start_timeline_export(
    timeline: TimelineSnapshot,
    renderer: RenderSession,
    target: ExportTarget,
    cancelled: Arc<AtomicBool>,
) -> Result<futures::channel::mpsc::UnboundedReceiver<ExportEvent>, ExportError> {
    let (progress, receiver) = futures::channel::mpsc::unbounded();
    thread::Builder::new()
        .name("zerium-export".to_owned())
        .spawn(move || {
            let result = export_timeline(timeline, renderer, target, &cancelled, &progress);
            let _ = progress.unbounded_send(ExportEvent::Finished(result));
        })
        .map_err(|source| ExportError::WorkerStart {
            worker: "export",
            source,
        })?;
    Ok(receiver)
}

fn export_timeline(
    timeline: TimelineSnapshot,
    renderer: RenderSession,
    target: ExportTarget,
    cancelled: &Arc<AtomicBool>,
    progress: &futures::channel::mpsc::UnboundedSender<ExportEvent>,
) -> Result<(), ExportError> {
    if cancelled.load(Ordering::Relaxed) {
        return Err(ExportError::Cancelled);
    }
    let settings = timeline.export_settings().clone();
    settings.validate()?;
    settings.validate_resolution(target.resolution)?;
    let end = timeline.end_frame_exclusive();
    if end == Frame::ZERO {
        return Err(ExportError::EmptyTimeline);
    }
    if target.frames.start < Frame::ZERO || target.frames.is_empty() || target.frames.end > end {
        return Err(ExportError::InvalidRange);
    }
    let frame_count = target.frame_count();
    let frames_to_decode = target.frames.clone();
    let timeline = refresh_media(timeline, settings.exports_audio())?;
    let frame_rate = timeline.frame_rate();
    let size = RenderSize::from(target.resolution);
    let audio_format = AudioFormat {
        sample_rate: settings.audio_sample_rate,
        channels: settings.audio_channels,
    };
    let audio_graph = if settings.exports_audio() {
        Some(AudioTimelineGraph::new(
            timeline.audio_snapshot(),
            audio_format,
            CalculationPolicy::Report,
        )?)
        .filter(|graph| !graph.is_empty())
    } else {
        None
    };
    if cancelled.load(Ordering::Relaxed) {
        return Err(ExportError::Cancelled);
    }
    let video_settings = EncodingSettings::from_project(
        &settings,
        target.resolution,
        frame_rate,
        audio_graph.as_ref().map(|_| audio_format),
    )?;
    let gpu = renderer.gpu().clone();
    let (mut frames, encoding) = gpu_operation(&gpu, || {
        VideoOutput::new(renderer, EXPORT_PIPELINE_DEPTH, video_settings).map_err(Into::into)
    })?;
    thread::scope(|scope| {
        let (frames_to_write, video_frames) = mpsc::sync_channel(EXPORT_PIPELINE_DEPTH);
        let writer_failed = frames.failure_signal();
        let writer_worker = thread::Builder::new()
            .name("zerium-export-encoder".to_owned())
            .spawn_scoped(scope, move || {
                let result = write_output(
                    target,
                    video_settings,
                    video_frames,
                    audio_graph,
                    encoding,
                    cancelled,
                );
                if result.is_err() {
                    writer_failed.store(true, Ordering::Release);
                }
                result
            })
            .map_err(|error| ExportError::WorkerStart {
                worker: "video encoding",
                source: error,
            })?;
        // Scene evaluation, video decoding, and text rasterization run ahead on a
        // worker so the render thread only waits on the GPU, never on the CPU.
        let (decoded_scenes_tx, decoded_scenes_rx) = mpsc::sync_channel(DECODE_PREFETCH_FRAMES);
        let decode_gpu = gpu.clone();
        let decode_worker = thread::Builder::new()
            .name("zerium-export-decode".to_owned())
            .spawn_scoped(scope, move || {
                decode_scenes(
                    timeline,
                    &decode_gpu,
                    size,
                    frames_to_decode,
                    decoded_scenes_tx,
                    cancelled,
                )
            })
            .map_err(|error| ExportError::WorkerStart {
                worker: "video decoding",
                source: error,
            })?;

        // Bound UI traffic to about 100 updates, even for long exports.
        let progress_interval = frame_count.div_ceil(100);
        let render_result: Result<(), ExportError> = (|| {
            for _ in 0..frame_count {
                if cancelled.load(Ordering::Relaxed) {
                    return Err(ExportError::Cancelled);
                }
                let (frame_index, scene) =
                    decoded_scenes_rx
                        .recv()
                        .map_err(|_| ExportError::WorkerStopped {
                            worker: "video decoding",
                        })??;
                if frames.is_full()
                    && let Some(frame) =
                        gpu_operation(&gpu, || frames.finish_next(cancelled).map_err(Into::into))?
                {
                    send_frame(&frames_to_write, frame)?;
                }
                gpu_operation(&gpu, || {
                    frames
                        .submit(frame_index, &scene, cancelled)
                        .map_err(|error| {
                            if cancelled.load(Ordering::Relaxed) {
                                ExportError::Cancelled
                            } else {
                                error.into()
                            }
                        })
                })?;
                let completed = frame_index + 1;
                if completed == frame_count || completed.is_multiple_of(progress_interval) {
                    let _ = progress.unbounded_send(ExportEvent::Frame(completed));
                }
            }
            while let Some(frame) =
                gpu_operation(&gpu, || frames.finish_next(cancelled).map_err(Into::into))?
            {
                if cancelled.load(Ordering::Relaxed) {
                    return Err(ExportError::Cancelled);
                }
                send_frame(&frames_to_write, frame)?;
            }
            gpu_operation(&gpu, || frames.finish().map_err(Into::into))?;
            frames_to_write.send(WriterMessage::Complete).map_err(|_| {
                ExportError::WorkerStopped {
                    worker: "video encoder",
                }
            })?;
            Ok(())
        })();
        drop(decoded_scenes_rx);
        let decode_result = decode_worker.join();
        drop(frames_to_write);
        let encoding_result = writer_worker.join().unwrap_or_else(|_| {
            Err(ExportError::WorkerStopped {
                worker: "video encoding",
            })
        });
        match encoding_result {
            // A closed input can follow an upstream failure. Preserve that
            // failure, while writer errors and cancellation take precedence.
            Ok(()) | Err(ExportError::InputClosed) => {
                render_result?;
                decode_result.map_err(|_| ExportError::WorkerStopped {
                    worker: "video decoding",
                })?;
                encoding_result
            }
            Err(error) => Err(error),
        }
    })
}

/// Prefetch ordinary inputs. Sequence requests are resolved in render order.
#[derive(Default)]
struct ExportFrames {
    cache: FrameCache,
    producers: HashMap<WorkerAffinity<FrameStreamKey>, FrameProducer>,
}

impl ExportFrames {
    fn evaluate(
        &mut self,
        timeline: &TimelineSnapshot,
        time: Time,
        size: RenderSize,
        gpu: &GpuContext,
        cancelled: &AtomicBool,
    ) -> Result<RenderScene, ExportError> {
        let mut active = HashSet::new();
        let mut frames = HashMap::<_, Arc<_>>::new();
        let scene = RenderScene::evaluate(
            timeline,
            time,
            size,
            CalculationPolicy::Report,
            |stream, request| {
                if cancelled.load(Ordering::Relaxed) {
                    return Err(ExportError::Cancelled);
                }
                let key = request.affinity(&stream);
                active.insert(key.clone());
                // Equal requests from different sampling branches share this
                // scene's pixels without sharing their decoder state.
                if let Some(frame) = frames.get(&request) {
                    return Ok(Some(Arc::clone(frame)));
                }
                let producer = self
                    .producers
                    .entry(key)
                    .or_insert_with(|| FrameProducer::new(self.cache.clone()));
                let frame = producer.produce(&request, Some(gpu), cancelled)?.frame;
                frames.insert(request, frame.clone());
                Ok(Some(frame))
            },
        )?;
        self.producers
            .retain(|key, _| key.is_shared() || active.contains(key));
        Ok(scene)
    }
}

fn decode_scenes(
    timeline: TimelineSnapshot,
    gpu: &GpuContext,
    size: RenderSize,
    frames: Range<Frame>,
    scenes: mpsc::SyncSender<Result<(u64, RenderScene), ExportError>>,
    cancelled: &Arc<AtomicBool>,
) {
    let mut inputs = ExportFrames::default();
    for position in frames.start.get()..frames.end.get() {
        if cancelled.load(Ordering::Relaxed) {
            break;
        }
        let frame = Frame::new(position);
        let frame_index = (frame - frames.start).get() as u64;
        let render_time = Time::from_frame(frame, timeline.frame_rate());
        let result = gpu_operation(gpu, || {
            inputs.evaluate(&timeline, render_time, size, gpu, cancelled)
        })
        .map(|mut scene| {
            scene.cancelled = cancelled.clone();
            (frame_index, scene)
        });
        let failed = result.is_err();
        if scenes.send(result).is_err() || failed {
            break;
        }
    }
}

fn send_frame(
    sender: &mpsc::SyncSender<WriterMessage>,
    frame: VideoEncoderFrame,
) -> Result<(), ExportError> {
    sender
        .send(WriterMessage::Frame(frame))
        .map_err(|_| ExportError::WorkerStopped {
            worker: "video encoder",
        })
}

fn write_output(
    target: ExportTarget,
    video_settings: EncodingSettings,
    frames: mpsc::Receiver<WriterMessage>,
    mut audio_graph: Option<AudioTimelineGraph>,
    encoding: VideoEncoderInput,
    cancelled: &AtomicBool,
) -> Result<(), ExportError> {
    if cancelled.load(Ordering::Relaxed) {
        return Err(ExportError::Cancelled);
    }
    let output = target.path;
    let transaction = AtomicFileTransaction::new(&output).map_err(|error| ExportError::Io {
        action: "create output temporary file",
        path: output.clone(),
        source: error,
    })?;
    let mut encoder = MediaWriter::create(
        transaction.temporary_path(),
        video_settings,
        encoding,
        cancelled,
    )
    .map_err(ExportError::from)?;
    for message in frames {
        if cancelled.load(Ordering::Relaxed) {
            return Err(ExportError::Cancelled);
        }
        let WriterMessage::Frame(frame) = message else {
            encoder.finish().map_err(ExportError::from)?;
            if cancelled.load(Ordering::Relaxed) {
                return Err(ExportError::Cancelled);
            }
            transaction.commit().map_err(|error| ExportError::Io {
                action: "finalize output",
                path: output.clone(),
                source: error,
            })?;
            return Ok(());
        };
        let index = frame.index;
        encoder.write_video(frame).map_err(ExportError::from)?;
        if let Some(audio_graph) = &mut audio_graph {
            let audio = audio_graph.render_frame(target.frames.start + Frame::new(index))?;
            encoder.write_audio(&audio).map_err(ExportError::from)?;
        }
    }
    if cancelled.load(Ordering::Relaxed) {
        return Err(ExportError::Cancelled);
    }
    Err(ExportError::InputClosed)
}

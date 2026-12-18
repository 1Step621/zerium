//! One persistent media decode worker per consumer stream, driven by scene demand.
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use futures::channel::mpsc::UnboundedSender;

use crate::{
    app::preview::PreviewFrameEvent,
    engine::{
        input::{FrameRequest, MediaError, VisualDecodeSession},
        processing::visual::{DecodeStreamKey, VideoFrameUploader},
    },
};

#[derive(Clone)]
struct DecodeRequest {
    generation: u64,
    frame: FrameRequest,
    cancel: Arc<AtomicBool>,
}

pub(crate) struct DecodeWorker {
    requests: std::sync::mpsc::SyncSender<DecodeRequest>,
    active: Option<DecodeRequest>,
    handle: std::thread::JoinHandle<()>,
}

impl DecodeWorker {
    pub(crate) fn spawn(
        stream: DecodeStreamKey,
        uploader: Option<Arc<VideoFrameUploader>>,
        events: UnboundedSender<PreviewFrameEvent>,
    ) -> Result<Self, MediaError> {
        let (requests, receiver) = std::sync::mpsc::sync_channel(1);
        let handle = std::thread::Builder::new()
            .name("zerium-media-worker".to_owned())
            .spawn(move || run_decode_worker(stream, uploader, receiver, events))
            .map_err(|error| {
                MediaError::External(format!("Failed to start media decoder: {error}"))
            })?;
        Ok(Self {
            requests,
            active: None,
            handle,
        })
    }

    pub(crate) fn is_pending(&self) -> bool {
        self.active.is_some()
    }

    pub(crate) fn decode(&mut self, generation: u64, frame: FrameRequest) -> bool {
        debug_assert!(self.active.is_none());
        let request = DecodeRequest {
            generation,
            frame,
            cancel: Arc::new(AtomicBool::new(false)),
        };
        self.active = Some(request.clone());
        self.requests.try_send(request).is_ok()
    }

    pub(crate) fn is_finished(&self) -> bool {
        self.handle.is_finished()
    }

    pub(crate) fn unfinished_request(&mut self) -> Option<FrameRequest> {
        debug_assert!(self.is_finished());
        self.active.take().map(|active| active.frame)
    }

    pub(crate) fn complete(&mut self, generation: u64) -> Option<FrameRequest> {
        if self
            .active
            .as_ref()
            .is_some_and(|active| active.generation == generation)
        {
            self.active.take().map(|active| active.frame)
        } else {
            None
        }
    }
}

impl Drop for DecodeWorker {
    fn drop(&mut self) {
        // Closing the request channel releases the decoder on its own thread.
        // Cancellation never joins a live worker on the UI thread.
        if let Some(active) = &self.active {
            active.cancel.store(true, Ordering::Release);
        }
    }
}

fn run_decode_worker(
    stream: DecodeStreamKey,
    uploader: Option<Arc<VideoFrameUploader>>,
    requests: std::sync::mpsc::Receiver<DecodeRequest>,
    events: UnboundedSender<PreviewFrameEvent>,
) {
    let mut decoder = VisualDecodeSession::default();
    while let Ok(request) = requests.recv() {
        // Send a terminal event even on panic so an unchanged preview wakes.
        // Never use a decoder again after an unwind.
        let attempt = catch_unwind(AssertUnwindSafe(|| {
            decoder
                .decode(
                    &request.frame,
                    uploader.as_ref().map(|uploader| uploader.gpu()),
                    &request.cancel,
                )
                .and_then(|decoded| {
                    if request.cancel.load(Ordering::Acquire) {
                        return Err(MediaError::Cancelled);
                    }
                    if let Some(uploader) = &uploader {
                        uploader
                            .prepare(&decoded.frame)
                            .map_err(|error| MediaError::External(error.to_string()))?;
                    }
                    Ok(decoded)
                })
        }));
        let panicked = attempt.is_err();
        let sent = events.unbounded_send(PreviewFrameEvent {
            stream: stream.clone(),
            generation: request.generation,
            result: attempt.unwrap_or(Err(MediaError::WorkerStopped)),
        });
        if panicked || sent.is_err() {
            break;
        }
    }
}

//! A worker owns its producer and processes at most one outstanding job.
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
};

use futures::channel::mpsc::UnboundedSender;

use super::{PreviewFrameEvent, WorkerKey, demand::Job};
use crate::engine::{
    input::{FrameCache, FrameProducer, FrameRequest},
    processing::visual::{RenderError, VideoFrameUploader},
};

pub(super) struct FrameWorker {
    sender: mpsc::SyncSender<(u64, FrameRequest)>,
    active: Option<(u64, Job)>,
    cancelled: Arc<AtomicBool>,
    handle: thread::JoinHandle<()>,
    pub(super) cursor: usize,
}

impl FrameWorker {
    pub(super) fn spawn(
        key: WorkerKey,
        cache: FrameCache,
        uploader: Option<Arc<VideoFrameUploader>>,
        events: UnboundedSender<PreviewFrameEvent>,
    ) -> Result<Self, RenderError> {
        let (sender, receiver) = mpsc::sync_channel(1);
        let cancelled = Arc::new(AtomicBool::new(false));
        let stop = cancelled.clone();
        let handle = thread::Builder::new()
            .name("zerium-frame-worker".into())
            .spawn(move || {
                let mut producer = FrameProducer::new(cache.clone());
                while let Ok((generation, request)) = receiver.recv() {
                    let result = catch_unwind(AssertUnwindSafe(|| {
                        let frame = producer.produce(
                            &request,
                            uploader.as_ref().map(|u| u.gpu()),
                            &stop,
                        )?;
                        if let Some(uploader) = &uploader {
                            uploader.prepare(&frame.frame)?;
                        }
                        Ok(frame)
                    }))
                    .unwrap_or_else(|_| {
                        // Never reuse a producer after an unwind. Wake unchanged
                        // previews with a terminal result for this request.
                        producer = FrameProducer::new(cache.clone());
                        Err(RenderError::Backend("Preview frame worker panicked".into()))
                    });
                    if events
                        .unbounded_send(PreviewFrameEvent {
                            key: key.clone(),
                            generation,
                            result,
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .map_err(|error| RenderError::Backend(format!("Cannot start frame worker: {error}")))?;
        Ok(Self {
            sender,
            active: None,
            cancelled,
            handle,
            cursor: 0,
        })
    }

    pub(super) fn pending(&self) -> Option<&FrameRequest> {
        self.active.as_ref().map(|(_, job)| &job.request)
    }

    pub(super) fn start(&mut self, generation: u64, job: Job) -> Result<(), Job> {
        debug_assert!(self.active.is_none());
        if self
            .sender
            .try_send((generation, job.request.clone()))
            .is_err()
        {
            return Err(job);
        }
        self.active = Some((generation, job));
        Ok(())
    }

    pub(super) fn complete(&mut self, generation: u64) -> Option<Job> {
        self.active
            .take_if(|(active, _)| *active == generation)
            .map(|(_, job)| job)
    }

    pub(super) fn stop(self) -> thread::JoinHandle<()> {
        self.cancelled.store(true, Ordering::Release);
        drop(self.sender);
        self.handle
    }
}

//! Schedule visible frame requests and publish results on the UI thread.
mod demand;
mod selection;
mod worker;

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};

use self::{demand::FrameDemand, worker::FrameWorker};
use crate::engine::{
    input::{DecodedFrame, FrameCache, FrameRequest, VisualFrame, WorkerAffinity},
    processing::visual::{FrameStreamKey, RenderError, VideoFrameUploader},
};

type WorkerKey = WorkerAffinity<FrameStreamKey>;

pub(crate) struct PreviewFrameEvent {
    key: WorkerKey,
    generation: u64,
    result: Result<DecodedFrame, RenderError>,
}

pub(crate) struct PreviewFrameStatus {
    pub(crate) revision: u64,
    pub(crate) error: Option<String>,
    pub(crate) notifications: Vec<String>,
}

pub(crate) struct PreviewFrameScheduler {
    uploader: Option<Arc<VideoFrameUploader>>,
    cache: FrameCache,
    demand: FrameDemand,
    workers: HashMap<WorkerKey, FrameWorker>,
    stopping: Vec<std::thread::JoinHandle<()>>,
    next_generation: u64,
    events: UnboundedSender<PreviewFrameEvent>,
}

impl PreviewFrameScheduler {
    pub(crate) fn new(
        uploader: Option<VideoFrameUploader>,
    ) -> (Self, UnboundedReceiver<PreviewFrameEvent>) {
        let (events, event_receiver) = unbounded();
        (
            Self {
                uploader: uploader.map(Arc::new),
                cache: FrameCache::default(),
                demand: FrameDemand::default(),
                workers: HashMap::new(),
                stopping: Vec::new(),
                next_generation: 0,
                events,
            },
            event_receiver,
        )
    }

    pub(crate) fn begin_frame_demand(&mut self) {
        self.demand.begin();
    }

    pub(crate) fn request_frame(
        &mut self,
        stream: FrameStreamKey,
        request: FrameRequest,
    ) -> Option<Arc<VisualFrame>> {
        self.demand.request(stream, request.for_preview())
    }

    pub(crate) fn waiting_for_inputs(&self) -> bool {
        self.demand.waiting_for_inputs()
    }

    pub(crate) fn needs_redraw(&self) -> bool {
        self.demand.dirty
    }

    pub(crate) fn finish_frame_demand(&mut self) -> PreviewFrameStatus {
        self.demand.finish();
        self.stopping.retain(|thread| !thread.is_finished());
        for (_, worker) in self
            .workers
            .extract_if(|key, _| !key.is_shared() && !self.demand.uses(key))
        {
            self.stopping.push(worker.stop());
        }
        self.schedule();
        self.demand.snapshot()
    }

    pub(crate) fn handle_event(&mut self, event: PreviewFrameEvent) -> PreviewFrameStatus {
        if let Some(job) = self
            .workers
            .get_mut(&event.key)
            .and_then(|worker| worker.complete(event.generation))
        {
            self.demand.publish(job, event.result);
            self.schedule();
        }
        self.demand.snapshot()
    }

    fn schedule(&mut self) {
        // Re-evaluate all consumers after publication. A request shared by
        // independent clocks runs once even while its pixels are still pending.
        let mut pending = self
            .workers
            .values()
            .filter_map(FrameWorker::pending)
            .cloned()
            .collect::<HashSet<_>>();
        for key in self.demand.affinities().cloned().collect::<Vec<_>>() {
            let mut cursor = match self.workers.get(&key) {
                Some(worker) if worker.pending().is_some() => continue,
                Some(worker) if key.is_shared() => worker.cursor,
                _ => 0,
            };
            while let Some(job) = self.demand.next_job(&key, &mut cursor, &pending) {
                self.next_generation = self.next_generation.wrapping_add(1);
                let generation = self.next_generation;
                let worker = match self.worker_for(&key) {
                    Ok(worker) => worker,
                    Err(error) => {
                        self.demand.publish(job, Err(error));
                        continue;
                    }
                };
                worker.cursor = cursor;
                pending.insert(job.clone());
                match worker.start(generation, job) {
                    Ok(()) => break,
                    Err(job) => {
                        let worker = self.workers.remove(&key).expect("worker just started");
                        self.stopping.push(worker.stop());
                        self.demand.publish(
                            job,
                            Err(RenderError::Backend("Preview frame worker stopped".into())),
                        );
                    }
                }
            }
        }
    }

    fn worker_for(&mut self, key: &WorkerKey) -> Result<&mut FrameWorker, RenderError> {
        use std::collections::hash_map::Entry;
        match self.workers.entry(key.clone()) {
            Entry::Occupied(entry) => Ok(entry.into_mut()),
            Entry::Vacant(entry) => Ok(entry.insert(FrameWorker::spawn(
                key.clone(),
                self.cache.clone(),
                self.uploader.clone(),
                self.events.clone(),
            )?)),
        }
    }

    fn stop_all(&mut self) {
        self.stopping
            .extend(self.workers.drain().map(|(_, worker)| worker.stop()));
    }

    pub(crate) fn reset(&mut self) {
        self.stop_all();
        self.cache = FrameCache::default();
        self.demand.reset();
    }

    pub(crate) fn set_uploader(&mut self, uploader: Option<VideoFrameUploader>) {
        self.reset();
        self.uploader = uploader.map(Arc::new);
    }
}

impl Drop for PreviewFrameScheduler {
    fn drop(&mut self) {
        // Resetting stays non-blocking. At shutdown, release GPU resources
        // before the driver is unloaded.
        self.stop_all();
        for thread in self.stopping.drain(..) {
            if thread.join().is_err() {
                log::warn!("Preview frame worker panicked during shutdown");
            }
        }
    }
}

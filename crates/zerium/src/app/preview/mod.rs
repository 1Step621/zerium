//! Preview demand and decode-worker scheduling for the application.
mod demand;
mod worker;

use std::{collections::HashMap, sync::Arc};

use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};

use self::{demand::FrameDemand, worker::DecodeWorker};
use crate::engine::{
    input::{DecodedFrame, FrameRequest, MediaError, VisualFrame},
    processing::visual::{DecodeStreamKey, VideoFrameUploader},
};

pub(crate) struct PreviewFrameEvent {
    generation: u64,
    stream: DecodeStreamKey,
    result: Result<DecodedFrame, MediaError>,
}

pub(crate) struct PreviewFrameStatus {
    pub(crate) revision: u64,
    pub(crate) error: Option<String>,
    pub(crate) notifications: Vec<String>,
}

pub(crate) struct PreviewFrameScheduler {
    uploader: Option<Arc<VideoFrameUploader>>,
    demand: FrameDemand,
    workers: HashMap<DecodeStreamKey, DecodeWorker>,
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
                demand: FrameDemand::new(),
                workers: HashMap::new(),
                stopping: Vec::new(),
                next_generation: 0,
                events,
            },
            event_receiver,
        )
    }

    pub(crate) fn begin_frame_demand(&mut self) {
        self.demand.begin_frame_demand();
    }

    pub(crate) fn request_frame(
        &mut self,
        stream: DecodeStreamKey,
        request: FrameRequest,
    ) -> Option<Arc<VisualFrame>> {
        self.demand.request_frame(stream, request)
    }

    pub(crate) fn needs_redraw(&self) -> bool {
        self.demand.needs_redraw()
    }

    pub(crate) fn finish_frame_demand(&mut self) -> PreviewFrameStatus {
        let active = self.demand.finish();
        self.stopping.retain(|thread| !thread.is_finished());
        for (stream, mut worker) in self
            .workers
            .extract_if(|stream, worker| !active.contains(stream) || worker.is_finished())
        {
            if active.contains(&stream)
                && let Some(request) = worker.unfinished_request()
            {
                self.demand
                    .publish(&stream, request, Err(MediaError::WorkerStopped));
            }
            self.stopping.push(worker.stop());
        }
        for stream in active {
            self.decode_stream_if_needed(&stream);
        }
        self.demand.snapshot()
    }

    pub(crate) fn handle_event(&mut self, event: PreviewFrameEvent) -> PreviewFrameStatus {
        let PreviewFrameEvent {
            stream,
            generation,
            result,
        } = event;
        if let Some(request) = self
            .workers
            .get_mut(&stream)
            .and_then(|worker| worker.complete(generation))
        {
            if matches!(result, Err(MediaError::WorkerStopped)) {
                self.stop_worker(&stream);
            }
            self.demand.publish(&stream, request, result);
            self.decode_stream_if_needed(&stream);
        }
        self.demand.snapshot()
    }

    fn worker_for(&mut self, stream: &DecodeStreamKey) -> Result<&mut DecodeWorker, MediaError> {
        use std::collections::hash_map::Entry;
        match self.workers.entry(stream.clone()) {
            Entry::Occupied(entry) => Ok(entry.into_mut()),
            Entry::Vacant(entry) => Ok(entry.insert(DecodeWorker::spawn(
                stream.clone(),
                self.uploader.clone(),
                self.events.clone(),
            )?)),
        }
    }

    fn decode_stream_if_needed(&mut self, stream: &DecodeStreamKey) {
        // Keep one outstanding decode. Publish its result before scheduling from
        // the latest visible demand, without cancelling work on every movement.
        if self
            .workers
            .get(stream)
            .is_some_and(|worker| worker.is_pending())
        {
            return;
        }
        let Some(requested) = self.demand.next_request(stream) else {
            return;
        };
        self.next_generation = self.next_generation.wrapping_add(1);
        let generation = self.next_generation;
        let worker = match self.worker_for(stream) {
            Ok(worker) => worker,
            Err(error) => {
                self.demand.publish(stream, requested, Err(error));
                return;
            }
        };
        if !worker.decode(generation, requested.clone()) {
            self.stop_worker(stream);
            self.demand
                .publish(stream, requested, Err(MediaError::WorkerStopped));
        }
    }

    fn stop_worker(&mut self, stream: &DecodeStreamKey) {
        if let Some(worker) = self.workers.remove(stream) {
            self.stopping.push(worker.stop());
        }
    }

    fn stop_all(&mut self) {
        self.stopping
            .extend(self.workers.drain().map(|(_, worker)| worker.stop()));
    }

    pub(crate) fn reset(&mut self) {
        self.stop_all();
        self.demand.reset();
    }

    pub(crate) fn set_uploader(&mut self, uploader: Option<VideoFrameUploader>) {
        self.reset();
        self.uploader = uploader.map(Arc::new);
    }
}

impl Drop for PreviewFrameScheduler {
    fn drop(&mut self) {
        // Seeking and resetting must stay non-blocking. At shutdown, let every
        // decoder release its GPU resources before the driver is unloaded.
        self.stop_all();
        for thread in self.stopping.drain(..) {
            if thread.join().is_err() {
                log::warn!("Preview decode worker panicked during shutdown");
            }
        }
    }
}

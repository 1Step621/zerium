//! Byte-budgeted frame reuse shared by media readers and generated inputs.
use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, Mutex},
};

use super::{FrameRequest, VisualFrame};
use crate::engine::input::MediaError;

const RASTER_CACHE_BYTES: usize = 128 * 1024 * 1024;

struct CachedFrame {
    frame: Arc<VisualFrame>,
    last_used: u64,
}

/// A single retention budget for the workers of one preview or export.
#[derive(Clone, Default)]
pub(crate) struct FrameCache(Arc<Mutex<Cache>>);

impl FrameCache {
    pub(super) fn get_or_render(
        &self,
        key: FrameRequest,
        render: impl FnOnce() -> Result<Arc<VisualFrame>, MediaError>,
    ) -> Result<Arc<VisualFrame>, MediaError> {
        if let Some(frame) = self.0.lock().unwrap().get(&key) {
            return Ok(frame);
        }
        // Decode outside the lock. A concurrent worker may finish first.
        let frame = render()?;
        let mut cache = self.0.lock().unwrap();
        if let Some(existing) = cache.get(&key) {
            return Ok(existing);
        }
        cache.insert(key, &frame);
        Ok(frame)
    }
}

#[derive(Default)]
struct Cache {
    frames: HashMap<FrameRequest, CachedFrame>,
    recency: BTreeMap<u64, FrameRequest>,
    resident_bytes: usize,
    clock: u64,
}

impl Cache {
    fn next_tick(&mut self) -> u64 {
        if self.clock == u64::MAX {
            self.recency = std::mem::take(&mut self.recency)
                .into_values()
                .enumerate()
                .map(|(index, key)| {
                    let tick = index as u64;
                    self.frames.get_mut(&key).expect("cached frame").last_used = tick;
                    (tick, key)
                })
                .collect();
            self.clock = self.recency.len() as u64;
        }
        self.clock += 1;
        self.clock
    }

    fn make_room(&mut self, bytes: usize) -> bool {
        let Some(available) = RASTER_CACHE_BYTES.checked_sub(bytes) else {
            return false;
        };
        let mut remaining = self.resident_bytes;
        let mut evictions = Vec::new();
        // A live graph pins its exact pixel version, not all versions from the
        // same source. Never discard that identity to admit an unrelated raster.
        for (&tick, key) in &self.recency {
            if remaining <= available {
                break;
            }
            let cached = &self.frames[key];
            if Arc::strong_count(&cached.frame) == 1 {
                remaining -= cached.frame.byte_len();
                evictions.push(tick);
            }
        }
        for tick in evictions {
            let key = self.recency.remove(&tick).expect("cached recency");
            self.frames.remove(&key);
        }
        self.resident_bytes = remaining;
        remaining <= available
    }

    fn get(&mut self, key: &FrameRequest) -> Option<Arc<VisualFrame>> {
        let tick = self.next_tick();
        let cached = self.frames.get_mut(key)?;
        let key = self
            .recency
            .remove(&cached.last_used)
            .expect("cached recency");
        cached.last_used = tick;
        self.recency.insert(tick, key);
        Some(cached.frame.clone())
    }

    fn insert(&mut self, key: FrameRequest, frame: &Arc<VisualFrame>) {
        let bytes = frame.byte_len();
        if !self.make_room(bytes) {
            return;
        }
        let tick = self.next_tick();
        self.frames.insert(
            key.clone(),
            CachedFrame {
                frame: frame.clone(),
                last_used: tick,
            },
        );
        self.recency.insert(tick, key);
        self.resident_bytes += bytes;
    }
}

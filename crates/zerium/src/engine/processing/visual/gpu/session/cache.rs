//! Completed results and idle allocations share one retention budget per session.

use std::collections::{HashMap, HashSet, VecDeque};

use super::{RenderedSurface, resources::NodeResources};
use crate::engine::processing::visual::{
    gpu::plan::{
        execution::{ExecutionPlan, PlannedSurface},
        surfaces::SurfaceKey,
    },
    scene::RenderSize,
};

pub(super) type RetainedSurfaces = HashMap<SurfaceKey, RenderedSurface>;

pub(super) const RESOURCE_CACHE_BYTES: usize = 256 * 1024 * 1024;

#[derive(Default)]
pub(super) struct ResourceCache {
    retained: RetainedSurfaces,
    available: VecDeque<NodeResources>,
    available_bytes: usize,
    budget: usize,
    evicted_bytes: usize,
}

impl ResourceCache {
    pub(super) fn invalidate_surfaces(&mut self) {
        for (_, surface) in std::mem::take(&mut self.retained) {
            self.recycle(surface.resources);
        }
    }

    pub(super) fn cached_size(&self, key: SurfaceKey) -> Option<usize> {
        self.retained
            .get(&key)
            .map(|surface| surface.resources.size_bytes())
    }

    pub(super) fn begin_frame(&mut self, execution: &ExecutionPlan) {
        let requested: HashSet<_> = execution
            .surfaces
            .iter()
            .filter_map(PlannedSurface::cached_key)
            .collect();
        self.budget = execution.schedule.scratch_budget;
        self.trim();
        for (key, surface) in std::mem::take(&mut self.retained) {
            if requested.contains(&key) {
                self.retained.insert(key, surface);
            } else {
                self.recycle(surface.resources);
            }
        }
        self.evicted_bytes = 0;
    }

    /// The plan shares this result among consumers by its surface ID.
    pub(super) fn take_rendered(&mut self, key: SurfaceKey) -> Option<RenderedSurface> {
        self.retained.remove(&key)
    }

    // Publish this frame's results only after submission.
    pub(super) fn finish_frame(&mut self, retained: RetainedSurfaces) {
        self.retained = retained;
    }

    pub(super) fn take(&mut self, size: RenderSize, uniform_size: u64) -> Option<NodeResources> {
        let index = self
            .available
            .iter()
            .rposition(|resource| resource.satisfies(size, uniform_size))?;
        let resource = self.available.remove(index)?;
        self.available_bytes -= resource.size_bytes();
        Some(resource)
    }

    pub(super) fn recycle(&mut self, resource: NodeResources) {
        let bytes = resource.size_bytes();
        if bytes > self.budget {
            self.evicted_bytes += bytes;
            return;
        }
        self.available.push_back(resource);
        self.available_bytes += bytes;
        self.trim();
    }

    fn trim(&mut self) {
        while self.available_bytes > self.budget {
            let bytes = self
                .available
                .pop_front()
                .expect("nonempty scratch pool")
                .size_bytes();
            self.available_bytes -= bytes;
            self.evicted_bytes += bytes;
        }
    }

    /// Released allocations can still be referenced by the command encoder.
    pub(super) fn take_evicted_bytes(&mut self) -> usize {
        std::mem::take(&mut self.evicted_bytes)
    }
}

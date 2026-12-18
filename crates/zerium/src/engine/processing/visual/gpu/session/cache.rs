//! Completed results and idle allocations share one retention budget per session.

use std::collections::{HashMap, HashSet};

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
    available: Vec<NodeResources>,
}

impl ResourceCache {
    pub(super) fn invalidate_surfaces(&mut self) {
        self.available
            .extend(self.retained.drain().map(|(_, surface)| surface.resources));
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
        let unused = self.retained.extract_if(|key, _| !requested.contains(key));
        self.available
            .extend(unused.map(|(_, surface)| surface.resources));
    }

    /// The plan shares this result among consumers by its surface ID.
    pub(super) fn take_rendered(&mut self, key: SurfaceKey) -> Option<RenderedSurface> {
        self.retained.remove(&key)
    }

    // Publish this frame's results only after submission.
    pub(super) fn finish_frame(&mut self, retained: RetainedSurfaces) {
        self.retained = retained;
        self.trim();
    }

    pub(super) fn take(&mut self, size: RenderSize, uniform_size: u64) -> Option<NodeResources> {
        let index = self
            .available
            .iter()
            .rposition(|resource| resource.satisfies(size, uniform_size))?;
        Some(self.available.remove(index))
    }

    pub(super) fn recycle(&mut self, resource: NodeResources) {
        self.available.push(resource);
    }

    fn trim(&mut self) {
        // The planner reserves results first. Only the remaining budget can
        // retain scratch allocations, including frame conversion and blending.
        // Live inputs and targets required to render a frame are not cache space.
        let retained_bytes = self
            .retained
            .values()
            .map(|surface| surface.resources.size_bytes())
            .sum();
        let mut remaining = RESOURCE_CACHE_BYTES.saturating_sub(retained_bytes);
        // Prefer allocations used most recently, preserving that order next frame.
        self.available.reverse();
        self.available.retain(|resource| {
            let bytes = resource.size_bytes();
            if bytes > remaining {
                return false;
            }
            remaining -= bytes;
            true
        });
        self.available.reverse();
    }
}

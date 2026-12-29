//! Turn surface recipes into commands without keeping every shared result alive.
use std::cmp::Reverse;

use zerium_core::project::BlendMode;

use super::{
    execution::{ExecutionCommand, PlacedSurface, PlannedSurface, SurfaceId, SurfaceTask},
    surfaces::SurfaceKey,
};
use crate::engine::processing::visual::{RenderError, gpu::surface_size_bytes};

pub(crate) struct Schedule {
    roots: Vec<(PlacedSurface, BlendMode)>,
    steps: Vec<Step>,
    pub(crate) scratch_budget: usize,
}

struct Step {
    inputs: Vec<SurfaceId>,
    lifetime: Lifetime,
}

enum Lifetime {
    /// Only keep this result while a pending operation needs it.
    Operand,
    /// Share within this frame, including across disjoint consumer branches.
    Frame,
    /// Keep for the next frame too.
    Retained(SurfaceKey),
}

#[derive(Clone, Default)]
struct Usage {
    consumers: usize,
    root: bool,
    stable_boundary: bool,
    last_consumer: Option<usize>,
}

impl Schedule {
    pub(super) fn new(
        surfaces: &[PlannedSurface],
        roots: Vec<(PlacedSurface, BlendMode)>,
        mut budget: usize,
    ) -> Self {
        let mut usage = vec![Usage::default(); surfaces.len()];
        let mut steps = Vec::with_capacity(surfaces.len());
        for (index, surface) in surfaces.iter().enumerate() {
            let mut inputs = surface.dependencies();
            // Duplicate bindings and repeated array layers still need just one
            // live operand. Preserve the order of first use, including source
            // before input in a reduction.
            inputs.retain(|id| {
                let entry = &mut usage[id.index()];
                if entry.last_consumer.replace(index) == Some(index) {
                    return false;
                }
                entry.consumers += 1;
                entry.stable_boundary |= !surface.unchanged && surfaces[id.index()].unchanged;
                true
            });
            steps.push(Step {
                inputs,
                lifetime: Lifetime::Operand,
            });
        }
        for (source, _) in &roots {
            let entry = &mut usage[source.id.index()];
            entry.root = true;
            entry.consumers += 1;
        }

        // Cache hits cut off graph expansion. Their recipes cannot be replayed,
        // and their total size already fits the preceding frame's budget.
        let mut candidates = Vec::new();
        for (index, surface) in surfaces.iter().enumerate() {
            let entry = &usage[index];
            if let SurfaceTask::Cached { key, bytes } = surface.task {
                budget = budget
                    .checked_sub(bytes)
                    .expect("cache hits fit retention budget");
                steps[index].lifetime = Lifetime::Retained(key);
            } else if entry.root || entry.stable_boundary || entry.consumers > 1 {
                candidates.push(index);
            }
        }
        candidates.sort_by_key(|&index| {
            let entry = &usage[index];
            Reverse((entry.root, entry.stable_boundary, entry.consumers))
        });
        for index in candidates {
            let (bytes, lifetime) = match &surfaces[index].task {
                SurfaceTask::Raster {
                    key,
                    raster,
                    operation,
                    ..
                } => (
                    surface_size_bytes(raster.size())
                        .saturating_add(operation.uniform_bytes().len()),
                    Lifetime::Retained(*key),
                ),
                SurfaceTask::NativeFrame { frame, .. } if usage[index].consumers > 1 => {
                    (surface_size_bytes(frame.size()), Lifetime::Frame)
                }
                _ => continue,
            };
            if bytes <= budget {
                steps[index].lifetime = lifetime;
                budget -= bytes;
            }
        }
        Self {
            roots,
            steps,
            scratch_budget: budget,
        }
    }

    /// Stream postorder commands so the size of the plan depends on the DAG,
    /// even when an evicted recipe must be evaluated many times.
    pub(crate) fn run(
        &self,
        mut emit: impl FnMut(ExecutionCommand) -> Result<(), RenderError>,
    ) -> Result<(), RenderError> {
        enum Visit {
            Acquire(SurfaceId),
            Render(SurfaceId),
        }
        let mut pins = vec![0usize; self.steps.len()];
        let mut stack = Vec::new();
        for &(source, blend_mode) in &self.roots {
            stack.push(Visit::Acquire(source.id));
            while let Some(visit) = stack.pop() {
                match visit {
                    Visit::Acquire(id) => {
                        let count = &mut pins[id.index()];
                        *count += 1;
                        if *count > 1 {
                            continue;
                        }
                        let step = &self.steps[id.index()];
                        // A reserved surface has one extra owner until frame end.
                        if !matches!(step.lifetime, Lifetime::Operand) {
                            *count += 1;
                        }
                        stack.push(Visit::Render(id));
                        stack.extend(step.inputs.iter().rev().copied().map(Visit::Acquire));
                    }
                    Visit::Render(id) => {
                        emit(ExecutionCommand::Render(id))?;
                        for &input in &self.steps[id.index()].inputs {
                            release(&mut pins, input, &mut emit)?;
                        }
                    }
                }
            }
            emit(ExecutionCommand::Composite { source, blend_mode })?;
            release(&mut pins, source.id, &mut emit)?;
        }
        for (index, step) in self.steps.iter().enumerate() {
            let id = SurfaceId(index);
            match step.lifetime {
                Lifetime::Operand => debug_assert_eq!(pins[index], 0),
                Lifetime::Frame => emit(ExecutionCommand::Release(id))?,
                Lifetime::Retained(key) => emit(ExecutionCommand::Retain { surface: id, key })?,
            }
        }
        Ok(())
    }
}

fn release(
    pins: &mut [usize],
    id: SurfaceId,
    emit: &mut impl FnMut(ExecutionCommand) -> Result<(), RenderError>,
) -> Result<(), RenderError> {
    pins[id.index()] -= 1;
    if pins[id.index()] == 0 {
        emit(ExecutionCommand::Release(id))?;
    }
    Ok(())
}

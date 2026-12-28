//! Lower the logical DAG to self-contained image tasks and an ordered execution
//! plan. The encoder needs only this plan, never the logical graph.

use std::{collections::HashMap, sync::Arc};

use zerium_core::project::BlendMode;
use zerium_shader::{EffectShaderId, ImageBinding, ItemShaderId};

use crate::engine::{
    input::VisualFrame,
    processing::visual::{
        gpu::{
            PROPERTY_WORD_SIZE,
            device::interface::{GpuItem, GpuPass, GpuSurface},
            plan::{
                ImageInput, NodeIdentityCache, PassKind, Placed, PlacedNode, RenderGraph,
                RenderNodeId, RenderNodeKind,
                surfaces::{RenderRequest, SurfaceKey, SurfaceOutput, SurfaceRaster},
            },
            surface_size_bytes,
        },
        scene::{RasterGrid, RenderError, RenderScene, RenderSize, RenderView, SurfaceRect},
    },
};

/// Only data needed by physical tasks that survive cache lookup is packed here.
#[derive(Default)]
pub(crate) struct RenderData {
    pub(crate) items: Vec<GpuItem>,
    pub(crate) properties: Vec<u8>,
    /// Unique by Arc identity; upload preparation relies on graph interning.
    pub(crate) frames: Vec<Arc<VisualFrame>>,
}

impl RenderData {
    fn push_properties(&mut self, properties: &[u8]) -> Result<GpuItem, RenderError> {
        let property_offset = u32::try_from(self.properties.len() / PROPERTY_WORD_SIZE)
            .map_err(|_| RenderError::ResourceLimit("property offset exceeds u32".into()))?;
        let property_size = u32::try_from(properties.len())
            .map_err(|_| RenderError::ResourceLimit("property size exceeds u32".into()))?;
        self.properties.extend_from_slice(properties);
        self.properties.resize(
            self.properties.len().next_multiple_of(PROPERTY_WORD_SIZE),
            0,
        );
        Ok(GpuItem {
            property_offset,
            property_size,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct SurfaceId(usize);

impl SurfaceId {
    pub(crate) const fn index(self) -> usize {
        self.0
    }
}

pub(crate) type PlacedSurface = Placed<SurfaceId>;

#[derive(Debug)]
pub(crate) enum ExecutionCommand {
    Render(SurfaceId),
    Composite {
        source: PlacedSurface,
        blend_mode: BlendMode,
    },
    /// The last consumer has been encoded; this allocation may now be overwritten.
    Release(SurfaceId),
    /// Move a completed, allocated raster into the next frame's cache.
    Retain {
        surface: SurfaceId,
        key: SurfaceKey,
    },
}

/// Inputs and shader state belong to the operation that consumes them. There is
/// no separate input-kind tag to reconcile with a logical node during encoding.
pub(crate) enum RasterOperation {
    Clear,
    Item {
        shader: ItemShaderId,
        instance: u32,
        images: Vec<(ImageBinding, PlacedSurface)>,
        uniform: GpuSurface,
    },
    Pass {
        shader: EffectShaderId,
        kind: PassKind,
        images: Vec<(ImageBinding, PlacedSurface)>,
        uniform: GpuPass,
    },
    Composite {
        children: Vec<(BlendMode, PlacedSurface)>,
    },
    View {
        input: PlacedSurface,
        view: RenderView,
    },
}

impl RasterOperation {
    pub(crate) fn uniform_bytes(&self) -> &[u8] {
        match self {
            Self::Item { uniform, .. } => bytemuck::bytes_of(uniform),
            Self::Pass { uniform, .. } => bytemuck::bytes_of(uniform),
            _ => &[],
        }
    }

    fn dependencies(&self) -> Vec<SurfaceId> {
        let mut ids = match self {
            Self::Item { images, .. } | Self::Pass { images, .. } => {
                images.iter().map(|(_, surface)| surface.id).collect()
            }
            Self::Composite { children } => {
                children.iter().map(|(_, surface)| surface.id).collect()
            }
            Self::View { input, .. } => vec![input.id],
            Self::Clear => Vec::new(),
        };
        // Binding the same image twice still constitutes one consumer operation.
        ids.sort_unstable();
        ids.dedup();
        ids
    }
}

pub(crate) enum SurfaceTask {
    Transparent {
        bounds: SurfaceRect,
    },
    Cached {
        key: SurfaceKey,
        bytes: usize,
    },
    NativeFrame {
        index: usize,
        bounds: SurfaceRect,
    },
    Raster {
        key: SurfaceKey,
        bounds: SurfaceRect,
        raster: SurfaceRaster,
        // Keep cache-hit tasks compact; shader state is needed only for raster work.
        operation: Box<RasterOperation>,
    },
}

pub(crate) struct PlannedSurface {
    unchanged: bool,
    pub(crate) task: SurfaceTask,
}

impl PlannedSurface {
    pub(crate) fn cached_key(&self) -> Option<SurfaceKey> {
        match self.task {
            SurfaceTask::Cached { key, .. } => Some(key),
            _ => None,
        }
    }

    fn dependencies(&self) -> Vec<SurfaceId> {
        match &self.task {
            SurfaceTask::Raster { operation, .. } => operation.dependencies(),
            _ => Vec::new(),
        }
    }

    fn retention(&self) -> Option<(SurfaceKey, usize)> {
        match &self.task {
            SurfaceTask::Cached { key, bytes } => Some((*key, *bytes)),
            SurfaceTask::Raster {
                key,
                raster,
                operation,
                ..
            } => Some((
                *key,
                surface_size_bytes(raster.size()).saturating_add(operation.uniform_bytes().len()),
            )),
            _ => None,
        }
    }
}

#[derive(Default)]
pub(crate) struct ExecutionPlan {
    pub(crate) background: [f32; 4],
    pub(crate) data: RenderData,
    pub(crate) commands: Vec<ExecutionCommand>,
    pub(crate) surfaces: Vec<PlannedSurface>,
}

struct ExecutionPlanner<'a> {
    graph: &'a RenderGraph,
    composition_size: RenderSize,
    limit: u32,
    cached_size: &'a dyn Fn(SurfaceKey) -> Option<usize>,
    by_key: HashMap<SurfaceKey, SurfaceId>,
    shader_data: Vec<Option<PreparedShader>>,
    output: ExecutionPlan,
}

/// Different rasters of one logical shader share their constant GPU data.
#[derive(Clone, Copy)]
struct PreparedShader {
    properties: GpuItem,
    item_instance: Option<u32>,
}

#[derive(Clone, Default)]
struct SurfaceUsage {
    count: usize,
    root: bool,
    stable_boundary: bool,
    release_command: usize,
}

impl ExecutionPlanner<'_> {
    fn properties(&mut self, node: RenderNodeId, bytes: &[u8]) -> Result<GpuItem, RenderError> {
        if let Some(prepared) = self.shader_data[node.index()] {
            return Ok(prepared.properties);
        }
        let properties = self.output.data.push_properties(bytes)?;
        self.shader_data[node.index()] = Some(PreparedShader {
            properties,
            item_instance: None,
        });
        Ok(properties)
    }

    fn item_instance(&mut self, node: RenderNodeId, bytes: &[u8]) -> Result<u32, RenderError> {
        let properties = self.properties(node, bytes)?;
        let prepared = self.shader_data[node.index()]
            .as_mut()
            .expect("shader properties were prepared");
        if let Some(instance) = prepared.item_instance {
            return Ok(instance);
        }
        let instance = u32::try_from(self.output.data.items.len()).map_err(|_| {
            RenderError::ResourceLimit("too many visible items in one frame".into())
        })?;
        self.output.data.items.push(properties);
        prepared.item_instance = Some(instance);
        Ok(instance)
    }

    fn images(
        &mut self,
        images: &[ImageInput],
        grid: RasterGrid,
    ) -> Result<Vec<(ImageBinding, PlacedSurface)>, RenderError> {
        images
            .iter()
            .map(|image| {
                let input = self.request(
                    image.node,
                    RenderRequest {
                        bounds: image.node.bounds(&self.graph.nodes),
                        grid,
                    },
                )?;
                Ok((image.binding, input))
            })
            .collect()
    }

    fn operation(
        &mut self,
        node: RenderNodeId,
        raster: SurfaceRaster,
    ) -> Result<RasterOperation, RenderError> {
        let description = &self.graph.nodes[node.index()];
        let (rect, size, grid) = (raster.rect(), raster.size(), raster.grid());
        let composition_size = [
            self.composition_size.width as f32,
            self.composition_size.height as f32,
        ];
        let surface_min = rect.min.map(|v| v as f32);
        let surface_size = rect.extent().map(|v| v as f32);
        Ok(match &description.kind {
            RenderNodeKind::Transparent => RasterOperation::Clear,
            RenderNodeKind::Item {
                shader,
                properties,
                images,
            } => {
                let images = self.images(images, grid)?;
                let instance = self.item_instance(node, properties)?;
                RasterOperation::Item {
                    shader: shader.clone(),
                    instance,
                    images,
                    uniform: GpuSurface {
                        output_size: [size.width as f32, size.height as f32],
                        composition_size,
                        surface_min,
                        surface_size,
                    },
                }
            }
            RenderNodeKind::Pass { images, pass } => {
                let images = self.images(images, grid)?;
                let properties = self.properties(node, &pass.properties)?;
                let uniform = GpuPass {
                    property_offset: properties.property_offset,
                    property_size: properties.property_size,
                    sample_index: pass.temporal.index,
                    sample_count: pass.temporal.count,
                    frame_offset: pass.temporal.frame_offset,
                    sample_progress: pass.temporal.progress,
                    composition_size,
                    surface_min,
                    surface_size,
                    output_size: [size.width, size.height],
                };
                RasterOperation::Pass {
                    shader: pass.shader.clone(),
                    kind: pass.kind,
                    images,
                    uniform,
                }
            }
            RenderNodeKind::Composite { children } => {
                let request = RenderRequest {
                    bounds: grid.sampling_bounds(rect),
                    grid,
                };
                let mut inputs = Vec::new();
                for child in children {
                    if child
                        .node
                        .bounds(&self.graph.nodes)
                        .intersection(request.bounds)
                        .is_some()
                    {
                        inputs.push((child.blend_mode, self.request(child.node, request)?));
                    }
                }
                RasterOperation::Composite { children: inputs }
            }
            RenderNodeKind::View { input, view } => {
                let grid = grid.through_view(*view);
                RasterOperation::View {
                    input: self.request(
                        *input,
                        RenderRequest {
                            bounds: grid.sampling_bounds(view.source_bounds(rect)),
                            grid,
                        },
                    )?,
                    view: *view,
                }
            }
            RenderNodeKind::Frame { .. } => {
                unreachable!("native frames are resolved before raster lowering")
            }
        })
    }

    fn request(
        &mut self,
        node: PlacedNode,
        request: RenderRequest,
    ) -> Result<PlacedSurface, RenderError> {
        // Keep the producer's pixel grid stable. Only the requested coverage
        // moves back into its coordinate space; filtering happens at consumption.
        let bounds = request.bounds.translated(node.offset.map(|v| -v));
        let id = self.surface(node.id, RenderRequest { bounds, ..request })?;
        Ok(Placed {
            id,
            offset: node.offset,
        })
    }

    fn surface(
        &mut self,
        node: RenderNodeId,
        request: RenderRequest,
    ) -> Result<SurfaceId, RenderError> {
        let description = &self.graph.nodes[node.index()];
        let output = SurfaceOutput::resolve(description, request, self.limit)?
            .map(|output| (output.key(description.identity), output));
        if let Some((key, _)) = output
            && let Some(id) = self.by_key.get(&key)
        {
            return Ok(*id);
        }
        let task = match output {
            None => SurfaceTask::Transparent {
                bounds: description.bounds,
            },
            Some((_, SurfaceOutput::NativeFrame { frame })) => {
                let index = self.output.data.frames.len();
                self.output.data.frames.push(frame.clone());
                SurfaceTask::NativeFrame {
                    index,
                    bounds: description.bounds,
                }
            }
            Some((key, SurfaceOutput::Raster(raster))) => {
                if let Some(bytes) = (self.cached_size)(key) {
                    // Retained results cut off the dependency subtree entirely.
                    SurfaceTask::Cached { key, bytes }
                } else {
                    SurfaceTask::Raster {
                        key,
                        bounds: description.bounds,
                        raster,
                        operation: Box::new(self.operation(node, raster)?),
                    }
                }
            }
        };
        let id = SurfaceId(self.output.surfaces.len());
        self.output.surfaces.push(PlannedSurface {
            unchanged: description.unchanged,
            task,
        });
        if let Some((key, _)) = output {
            self.by_key.insert(key, id);
        }
        self.output.commands.push(ExecutionCommand::Render(id));
        Ok(id)
    }
}

impl ExecutionPlan {
    pub(crate) fn build(
        scene: &RenderScene,
        identities: &mut NodeIdentityCache,
        limit: u32,
        cached_size: impl Fn(SurfaceKey) -> Option<usize>,
        retention_budget: usize,
    ) -> Result<Self, RenderError> {
        let graph = RenderGraph::build(scene, identities)?;
        let mut output = {
            let mut planner = ExecutionPlanner {
                graph: &graph,
                composition_size: scene.composition_size,
                limit,
                cached_size: &cached_size,
                by_key: HashMap::new(),
                shader_data: vec![None; graph.nodes.len()],
                output: Self {
                    background: scene.background,
                    ..Self::default()
                },
            };
            let viewport = SurfaceRect::viewport(scene.composition_size);
            for root in &graph.roots {
                let source = planner.request(
                    root.layer.node,
                    RenderRequest {
                        bounds: viewport,
                        grid: RasterGrid::new(
                            scene.size,
                            scene.composition_size,
                            root.render_scale,
                        ),
                    },
                )?;
                planner.output.commands.push(ExecutionCommand::Composite {
                    source,
                    blend_mode: root.layer.blend_mode,
                });
            }
            planner.output
        };
        output.schedule_releases(retention_budget);
        Ok(output)
    }

    fn reads(&self, command: &ExecutionCommand) -> Vec<SurfaceId> {
        match command {
            ExecutionCommand::Render(id) => self.surfaces[id.index()].dependencies(),
            ExecutionCommand::Composite { source, .. } => vec![source.id],
            ExecutionCommand::Release(_) | ExecutionCommand::Retain { .. } => Vec::new(),
        }
    }

    fn schedule_releases(&mut self, mut budget: usize) {
        let mut usage = vec![SurfaceUsage::default(); self.surfaces.len()];
        let commands = std::mem::take(&mut self.commands);
        // The first consumer seen backwards is the final use. Record its release
        // now; the retention decision below can replace it without rereading inputs.
        for command in commands.into_iter().rev() {
            for id in self.reads(&command).into_iter().rev() {
                let entry = &mut usage[id.index()];
                if entry.count == 0 {
                    entry.release_command = self.commands.len();
                    self.commands.push(ExecutionCommand::Release(id));
                }
                entry.count += 1;
                if let ExecutionCommand::Render(consumer) = &command
                    && !self.surfaces[consumer.index()].unchanged
                    && self.surfaces[id.index()].unchanged
                {
                    entry.stable_boundary = true;
                }
            }
            if let ExecutionCommand::Composite { source, .. } = &command {
                usage[source.id.index()].root = true;
            }
            self.commands.push(command);
        }
        let mut candidates = (0..self.surfaces.len())
            .filter(|id| {
                usage[*id].root
                    || usage[*id].count > 1
                    || usage[*id].stable_boundary
                    || self.surfaces[*id].cached_key().is_some()
            })
            .collect::<Vec<_>>();
        candidates.sort_by_key(|id| {
            (
                std::cmp::Reverse(usage[*id].root),
                std::cmp::Reverse(usage[*id].stable_boundary),
                std::cmp::Reverse(usage[*id].count),
                *id,
            )
        });
        for index in candidates {
            if let Some((key, bytes)) = self.surfaces[index].retention()
                && bytes <= budget
            {
                budget -= bytes;
                self.commands[usage[index].release_command] = ExecutionCommand::Retain {
                    surface: SurfaceId(index),
                    key,
                };
            }
        }
        self.commands.reverse();
    }
}

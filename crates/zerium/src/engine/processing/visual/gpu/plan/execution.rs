//! Lower the logical DAG to self-contained image tasks and an ordered execution
//! plan. The encoder needs only this plan, never the logical graph.

use std::collections::{HashMap, VecDeque};

use super::schedule::Schedule;

use zerium_core::project::BlendMode;
use zerium_shader::{EffectShaderId, ItemShaderId};

use crate::engine::processing::visual::{
    gpu::{
        PROPERTY_WORD_SIZE,
        device::interface::{GpuItem, GpuPass, GpuSurface},
        plan::{
            BoundImage, ImageValue, Placed, PlacedNode, RenderGraph, RenderNodeId, RenderNodeKind,
            surfaces::{ImageGeometry, RenderRequest, SurfaceKey, SurfaceOutput, SurfaceRaster},
        },
    },
    scene::{
        FrameInput, RasterGrid, RenderError, RenderScene, RenderSize, RenderView, ShaderKind,
        SurfaceRect,
    },
};

/// Only data needed by physical tasks that survive cache lookup is packed here.
#[derive(Default)]
pub(crate) struct RenderData {
    pub(crate) items: Vec<GpuItem>,
    pub(crate) properties: Vec<u8>,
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
pub(crate) struct SurfaceId(pub(super) usize);

impl SurfaceId {
    pub(crate) const fn index(self) -> usize {
        self.0
    }
}

pub(crate) type PlacedSurface = Placed<SurfaceId>;

pub(crate) type PlannedImage = BoundImage<PlacedSurface, ImageGeometry>;

#[derive(Debug)]
pub(crate) enum ExecutionCommand {
    Render(SurfaceId),
    Composite {
        source: PlacedSurface,
        blend_mode: BlendMode,
    },
    /// No active consumer needs this allocation. A later read can render it again.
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
        images: Vec<PlannedImage>,
        uniform: GpuSurface,
    },
    Pass {
        shader: EffectShaderId,
        kind: ShaderKind,
        images: Vec<PlannedImage>,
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
        match self {
            Self::Item { images, .. } | Self::Pass { images, .. } => images
                .iter()
                .filter_map(|image| match &image.value {
                    ImageValue::Pixels(input) => Some(input.nodes()),
                    _ => None,
                })
                .flatten()
                .map(|node| node.id)
                .collect(),
            Self::Composite { children } => {
                children.iter().map(|(_, surface)| surface.id).collect()
            }
            Self::View { input, .. } => vec![input.id],
            Self::Clear => Vec::new(),
        }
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
        frame: FrameInput,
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
    pub(super) unchanged: bool,
    pub(crate) task: SurfaceTask,
}

impl PlannedSurface {
    pub(crate) fn cached_key(&self) -> Option<SurfaceKey> {
        match self.task {
            SurfaceTask::Cached { key, .. } => Some(key),
            _ => None,
        }
    }

    pub(super) fn dependencies(&self) -> Vec<SurfaceId> {
        match &self.task {
            SurfaceTask::Raster { operation, .. } => operation.dependencies(),
            _ => Vec::new(),
        }
    }
}

/// A surface ID identifies a reusable recipe. The schedule decides when its
/// result is resident and can evaluate the same recipe again after release.
pub(crate) struct ExecutionPlan {
    pub(crate) background: [f32; 4],
    pub(crate) data: RenderData,
    pub(crate) surfaces: Vec<PlannedSurface>,
    pub(crate) schedule: Schedule,
}

struct ExecutionPlanner<'a> {
    graph: &'a RenderGraph,
    composition_size: RenderSize,
    limit: u32,
    cached_size: &'a dyn Fn(SurfaceKey) -> Option<usize>,
    by_key: HashMap<SurfaceKey, SurfaceId>,
    pending: VecDeque<(RenderNodeId, Option<SurfaceOutput<'a>>)>,
    shader_data: Vec<Option<PreparedShader>>,
    data: RenderData,
    surfaces: Vec<PlannedSurface>,
}

/// Different rasters of one logical shader share their constant GPU data.
#[derive(Clone, Copy)]
struct PreparedShader {
    properties: GpuItem,
    item_instance: Option<u32>,
}

impl<'a> ExecutionPlanner<'a> {
    fn properties(&mut self, node: RenderNodeId, bytes: &[u8]) -> Result<GpuItem, RenderError> {
        if let Some(prepared) = self.shader_data[node.index()] {
            return Ok(prepared.properties);
        }
        let properties = self.data.push_properties(bytes)?;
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
        let instance = u32::try_from(self.data.items.len()).map_err(|_| {
            RenderError::ResourceLimit("too many visible items in one frame".into())
        })?;
        self.data.items.push(properties);
        prepared.item_instance = Some(instance);
        Ok(instance)
    }

    fn images(
        &mut self,
        images: &[BoundImage<PlacedNode>],
        grid: RasterGrid,
    ) -> Result<Vec<PlannedImage>, RenderError> {
        images
            .iter()
            .map(|image| {
                let request = |node: PlacedNode| RenderRequest {
                    bounds: node.bounds(&self.graph.nodes),
                    grid,
                };
                let value = match &image.value {
                    ImageValue::Count(count) => ImageValue::Count(*count),
                    ImageValue::Pixels(input) => {
                        ImageValue::Pixels(input.try_map(|node| self.request(node, request(node)))?)
                    }
                    ImageValue::Metadata(input) => {
                        ImageValue::Metadata(input.try_map(|node| {
                            ImageGeometry::resolve(node, &self.graph.nodes, grid)
                        })?)
                    }
                };
                Ok(BoundImage {
                    binding: image.binding,
                    value,
                })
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
        let description = &self.graph.nodes[node.id.index()];
        let output = SurfaceOutput::resolve(description, request.local(node), self.limit)?;
        // Surface IDs are queue positions, independent of draw order. Reserving
        // the ID now also deduplicates requests that are still pending.
        let mut enqueue = || {
            let id = SurfaceId(self.surfaces.len() + self.pending.len());
            self.pending.push_back((node.id, output));
            id
        };
        let id = match output {
            Some(output) => *self
                .by_key
                .entry(output.key(description.identity))
                .or_insert_with(enqueue),
            None => enqueue(),
        };
        Ok(Placed {
            id,
            offset: node.offset,
        })
    }

    /// Expand one level at a time. Building a raster operation enqueues its
    /// dependencies, while a cache hit never requests any of them.
    fn expand(&mut self) -> Result<(), RenderError> {
        while let Some(&(node, output)) = self.pending.front() {
            let description = &self.graph.nodes[node.index()];
            let bounds = description.bounds;
            let task = match output {
                None => SurfaceTask::Transparent { bounds },
                Some(SurfaceOutput::NativeFrame { frame }) => SurfaceTask::NativeFrame {
                    frame: frame.clone(),
                    bounds,
                },
                Some(output @ SurfaceOutput::Raster(raster)) => {
                    let key = output.key(description.identity);
                    if let Some(bytes) = (self.cached_size)(key) {
                        SurfaceTask::Cached { key, bytes }
                    } else {
                        SurfaceTask::Raster {
                            key,
                            bounds,
                            raster,
                            operation: Box::new(self.operation(node, raster)?),
                        }
                    }
                }
            };
            self.pending.pop_front();
            self.surfaces.push(PlannedSurface {
                unchanged: description.unchanged,
                task,
            });
        }
        Ok(())
    }
}

impl ExecutionPlan {
    pub(crate) fn build(
        scene: &RenderScene,
        graph: &RenderGraph,
        limit: u32,
        cached_size: impl Fn(SurfaceKey) -> Option<usize>,
        retention_budget: usize,
    ) -> Result<Self, RenderError> {
        let mut planner = ExecutionPlanner {
            graph,
            composition_size: scene.composition_size,
            limit,
            cached_size: &cached_size,
            by_key: HashMap::new(),
            pending: VecDeque::new(),
            shader_data: vec![None; graph.nodes.len()],
            surfaces: Vec::new(),
            data: RenderData::default(),
        };
        let mut roots = Vec::with_capacity(graph.roots.len());
        let viewport = SurfaceRect::viewport(scene.composition_size);
        for root in &graph.roots {
            let source = planner.request(
                root.layer.node,
                RenderRequest {
                    bounds: viewport,
                    grid: RasterGrid::new(scene.size, scene.composition_size, root.render_scale),
                },
            )?;
            roots.push((source, root.layer.blend_mode));
        }
        planner.expand()?;
        let schedule = Schedule::new(&planner.surfaces, roots, retention_budget);
        Ok(Self {
            background: scene.background,
            data: planner.data,
            surfaces: planner.surfaces,
            schedule,
        })
    }
}

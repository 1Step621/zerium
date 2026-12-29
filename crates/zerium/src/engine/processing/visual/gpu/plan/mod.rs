//! Logical frame graph and its lowering to ordered surface work.
mod effect;
pub(crate) mod execution;
mod schedule;
pub(crate) mod surfaces;

use std::{
    collections::HashMap,
    hash::{Hash, Hasher},
    sync::{Arc, Weak},
};

use zerium_core::project::BlendMode;
use zerium_shader::{EffectShaderId, ImageAccess, ImageBinding, ImageRead, ItemShaderId};

use crate::engine::{
    input::{FrameRequest, VisualFrame},
    processing::visual::scene::{
        BoundsContext, FrameInput, InputImage, RenderError, RenderInput, RenderItem,
        RenderNodeContent, RenderScene, ResolvedInput, SceneNodeId, ShaderKind, SurfaceRect,
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RenderNodeId(usize);

impl RenderNodeId {
    const fn index(self) -> usize {
        self.0
    }
}

/// Placement belongs to the reference. Multiple consumers can use one
/// raster at different positions, including in the same shader pass.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Placed<T> {
    pub(crate) id: T,
    pub(crate) offset: [f64; 2],
}

type PlacedNode = Placed<RenderNodeId>;
type PlacedKey = (RenderNodeIdentity, [u64; 2]);

impl PlacedNode {
    fn bounds(self, nodes: &[RenderNode]) -> SurfaceRect {
        nodes[self.id.index()].bounds.translated(self.offset)
    }

    fn key(self, nodes: &[RenderNode]) -> PlacedKey {
        (
            nodes[self.id.index()].identity,
            self.offset.map(f64::to_bits),
        )
    }
}

/// A root occurrence preserves composition order even when its node is shared.
struct RenderRoot {
    layer: RenderLayer,
    render_scale: u32,
}

struct RenderLayer {
    node: PlacedNode,
    blend_mode: BlendMode,
}

/// One binding per input, independent of the number of samples it contains.
#[derive(Clone)]
pub(crate) struct BoundImage<T, M = T> {
    pub(crate) binding: ImageBinding,
    pub(crate) value: ImageValue<T, M>,
}

#[derive(Clone)]
pub(crate) enum ImageValue<T, M = T> {
    Count(u32),
    Metadata(InputImage<M>),
    Pixels(InputImage<T>),
}

impl<T> BoundImage<T> {
    fn new(read: ImageRead, input: InputImage<T>) -> Self {
        let value = match read.access {
            ImageAccess::Count => {
                let InputImage::Sequence(samples) = input else {
                    unreachable!("only sequences have a count")
                };
                ImageValue::Count(samples.len() as u32)
            }
            ImageAccess::Metadata => ImageValue::Metadata(input),
            ImageAccess::Pixels => ImageValue::Pixels(input),
        };
        Self {
            binding: read.binding,
            value,
        }
    }
}

#[derive(PartialEq, Eq, Hash)]
enum ImageKey {
    Single(ImageBinding, PlacedKey),
    Sequence(ImageBinding, Vec<(PlacedKey, u32)>),
    Count(ImageBinding, u32),
    Metadata(ImageBinding, Vec<GeometryKey>),
}

#[derive(PartialEq, Eq, Hash)]
struct GeometryKey {
    bounds: [u64; 4],
    offset: [u64; 2],
    native: bool,
    frame_offset: u32,
}

struct RenderNode {
    identity: RenderNodeIdentity,
    /// The complete node description also existed in the previous frame.
    unchanged: bool,
    kind: RenderNodeKind,
    bounds: SurfaceRect,
}

enum RenderNodeKind {
    Transparent,
    Item {
        shader: ItemShaderId,
        properties: Arc<[u8]>,
        images: Vec<BoundImage<PlacedNode>>,
    },
    Frame {
        frame: FrameInput,
    },
    Composite {
        children: Vec<RenderLayer>,
    },
    View {
        input: PlacedNode,
        view: crate::engine::processing::visual::scene::RenderView,
    },
    Pass {
        images: Vec<BoundImage<PlacedNode>>,
        pass: ShaderPass,
    },
}

struct ShaderPass {
    shader: EffectShaderId,
    kind: ShaderKind,
    properties: Arc<[u8]>,
    temporal: TemporalSample,
}

/// Named shader values for one temporal reduction step. Identity keeps shader-visible float bits.
#[derive(Clone, Copy, Debug, Default)]
struct TemporalSample {
    index: u32,
    count: u32,
    frame_offset: f32,
    progress: f32,
}

impl TemporalSample {
    fn key(self) -> [u32; 4] {
        [
            self.index,
            self.count,
            self.frame_offset.to_bits(),
            self.progress.to_bits(),
        ]
    }
}

#[derive(Default)]
pub(crate) struct RenderGraph {
    nodes: Vec<RenderNode>,
    roots: Vec<RenderRoot>,
}

/// Reserve the Arc allocation's address while its identity is cached, without
/// retaining decoded pixels when a cached result no longer needs its inputs.
#[derive(Clone, Debug)]
struct FrameIdentity(Weak<VisualFrame>);

impl PartialEq for FrameIdentity {
    fn eq(&self, other: &Self) -> bool {
        self.0.ptr_eq(&other.0)
    }
}

impl Eq for FrameIdentity {}

impl Hash for FrameIdentity {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.as_ptr().hash(state);
    }
}

type RenderNodeKey = ([u64; 4], NodeContentKey);

#[derive(PartialEq, Eq, Hash)]
enum NodeContentKey {
    Transparent,
    Item {
        shader: ItemShaderId,
        images: Vec<ImageKey>,
        properties: Arc<[u8]>,
    },
    Frame(FrameIdentity),
    Sample(FrameRequest),
    Composite {
        children: Vec<(PlacedKey, BlendMode)>,
    },
    View {
        input: PlacedKey,
        view: [u32; 4],
    },
    Pass {
        images: Vec<ImageKey>,
        shader: EffectShaderId,
        properties: Arc<[u8]>,
        kind: ShaderKind,
        temporal: [u32; 4],
    },
}

impl RenderNodeKind {
    /// Keys are derived from the same definition that lowering consumes. Child
    /// identities keep equality independent of the size of dependency subtrees.
    fn key(&self, nodes: &[RenderNode]) -> NodeContentKey {
        let image_keys = |images: &[BoundImage<PlacedNode>]| {
            images
                .iter()
                .map(|image| match &image.value {
                    ImageValue::Count(count) => ImageKey::Count(image.binding, *count),
                    ImageValue::Metadata(value) => {
                        let geometry = |node: PlacedNode, time: f32| {
                            let source = &nodes[node.id.index()];
                            GeometryKey {
                                bounds: source.bounds.key(),
                                offset: node.offset.map(f64::to_bits),
                                native: matches!(source.kind, Self::Frame { .. }),
                                frame_offset: time.to_bits(),
                            }
                        };
                        ImageKey::Metadata(
                            image.binding,
                            match value {
                                InputImage::Single(node) => vec![geometry(*node, 0.)],
                                InputImage::Sequence(samples) => samples
                                    .iter()
                                    .map(|s| geometry(s.input, s.frame_offset))
                                    .collect(),
                            },
                        )
                    }
                    ImageValue::Pixels(InputImage::Single(node)) => {
                        ImageKey::Single(image.binding, node.key(nodes))
                    }
                    ImageValue::Pixels(InputImage::Sequence(samples)) => ImageKey::Sequence(
                        image.binding,
                        samples
                            .iter()
                            .map(|sample| (sample.input.key(nodes), sample.frame_offset.to_bits()))
                            .collect(),
                    ),
                })
                .collect()
        };
        match self {
            Self::Transparent => NodeContentKey::Transparent,
            Self::Item {
                shader,
                properties,
                images,
            } => NodeContentKey::Item {
                shader: shader.clone(),
                properties: properties.clone(),
                images: image_keys(images),
            },
            Self::Frame { frame } => match frame {
                FrameInput::Ready(frame) => {
                    NodeContentKey::Frame(FrameIdentity(Arc::downgrade(frame)))
                }
                FrameInput::Sampled { request, .. } => NodeContentKey::Sample(request.clone()),
            },
            Self::Composite { children } => NodeContentKey::Composite {
                children: children
                    .iter()
                    .map(|child| (child.node.key(nodes), child.blend_mode))
                    .collect(),
            },
            Self::View { input, view } => NodeContentKey::View {
                input: input.key(nodes),
                view: view.key(),
            },
            Self::Pass { images, pass } => NodeContentKey::Pass {
                images: image_keys(images),
                shader: pass.shader.clone(),
                properties: pass.properties.clone(),
                kind: pass.kind,
                temporal: pass.temporal.key(),
            },
        }
    }
}

/// Stable across consecutive frames while the node's complete description is unchanged.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct RenderNodeIdentity(u64);

/// Retains only the previous frame's descriptions. Keys contain child identities,
/// so hashing and equality never traverse the render graph.
#[derive(Default)]
pub(crate) struct NodeIdentityCache {
    previous: HashMap<RenderNodeKey, RenderNodeIdentity>,
    next: u64,
}

/// Entry-point dependencies, independent of the device's pipeline objects.
pub(super) trait ShaderInputs {
    fn item_inputs(&self, id: &ItemShaderId) -> &[ImageRead];
    fn effect_inputs(&self, id: &EffectShaderId) -> &[ImageRead];
}

fn named_images(
    inputs: &[ResolvedInput<'_, PlacedNode>],
    reads: &[ImageRead],
) -> Vec<BoundImage<PlacedNode>> {
    reads
        .iter()
        .filter_map(|&read| {
            let input = inputs.get(read.binding.index())?;
            Some(BoundImage::new(read, input.value.clone()))
        })
        .collect()
}

struct RenderGraphBuilder<'a> {
    identities: &'a mut NodeIdentityCache,
    scene: &'a RenderScene,
    shaders: &'a dyn ShaderInputs,
    output: RenderGraph,
    encoded_nodes: Vec<Option<PlacedNode>>,
    node_cache: HashMap<RenderNodeKey, RenderNodeId>,
}

impl RenderGraphBuilder<'_> {
    fn intern_node(&mut self, kind: RenderNodeKind, bounds: SurfaceRect) -> PlacedNode {
        let key = (bounds.key(), kind.key(&self.output.nodes));
        if let Some(id) = self.node_cache.get(&key) {
            return Placed {
                id: *id,
                offset: [0.; 2],
            };
        }

        let id = RenderNodeId(self.output.nodes.len());
        let previous = self.identities.previous.get(&key).copied();
        let identity = previous.unwrap_or_else(|| {
            self.identities.next = self
                .identities
                .next
                .checked_add(1)
                .expect("render node identity space exhausted");
            RenderNodeIdentity(self.identities.next)
        });
        self.output.nodes.push(RenderNode {
            identity,
            unchanged: previous.is_some(),
            kind,
            bounds,
        });
        self.node_cache.insert(key, id);
        Placed {
            id,
            offset: [0.; 2],
        }
    }

    fn resolve_inputs<'a>(
        &mut self,
        inputs: &'a [RenderInput],
    ) -> Result<Vec<ResolvedInput<'a, PlacedNode>>, RenderError> {
        inputs
            .iter()
            .map(|input| {
                let value = input.value.try_map(|id| self.encode_input(id))?;
                let bounds = value
                    .nodes()
                    .map(|node| node.bounds(&self.output.nodes))
                    .filter(|bounds| !bounds.is_empty())
                    .reduce(SurfaceRect::union)
                    .unwrap_or(SurfaceRect::EMPTY);
                Ok(ResolvedInput {
                    name: &input.id,
                    value,
                    bounds,
                })
            })
            .collect()
    }

    fn encode_input(&mut self, node: Option<SceneNodeId>) -> Result<PlacedNode, RenderError> {
        match node {
            Some(id) => self.encode_node(id),
            None => Ok(self.transparent(SurfaceRect::EMPTY)),
        }
    }

    fn encode_source(&mut self, item: &RenderItem) -> Result<PlacedNode, RenderError> {
        let inputs = self.resolve_inputs(&item.inputs)?;
        let viewport = SurfaceRect::viewport(self.scene.composition_size);
        let bounds = item
            .output_bounds
            .evaluate(&BoundsContext {
                input: viewport,
                source: viewport,
                viewport,
                images: &inputs,
            })
            .map_err(|error| RenderError::Bounds {
                owner: format!("Item {:?}", item.shader),
                source: error,
            })?;
        let kind = RenderNodeKind::Item {
            shader: item.shader.clone(),
            properties: item.properties.as_slice().into(),
            images: named_images(&inputs, self.shaders.item_inputs(&item.shader)),
        };
        Ok(self.intern_node(kind, bounds))
    }

    fn encode_frame(&mut self, frame: &FrameInput) -> PlacedNode {
        let bounds = SurfaceRect::viewport(frame.size());
        self.intern_node(
            RenderNodeKind::Frame {
                frame: frame.clone(),
            },
            bounds,
        )
    }

    fn transparent(&mut self, bounds: SurfaceRect) -> PlacedNode {
        self.intern_node(RenderNodeKind::Transparent, bounds)
    }

    fn encode_composite(&mut self, children: &[SceneNodeId]) -> Result<PlacedNode, RenderError> {
        let children = children
            .iter()
            .map(|child| {
                Ok(RenderLayer {
                    node: self.encode_node(*child)?,
                    blend_mode: self.scene.nodes[child.index()].blend_mode,
                })
            })
            .collect::<Result<Vec<_>, RenderError>>()?;
        let bounds = children
            .iter()
            .map(|child| child.node.bounds(&self.output.nodes))
            .filter(|bounds| !bounds.is_empty())
            .reduce(SurfaceRect::union)
            .unwrap_or(SurfaceRect::EMPTY);
        Ok(self.intern_node(RenderNodeKind::Composite { children }, bounds))
    }

    fn encode_node(&mut self, id: SceneNodeId) -> Result<PlacedNode, RenderError> {
        if let Some(plan) = self.encoded_nodes[id.index()] {
            return Ok(plan);
        }

        let node = &self.scene.nodes[id.index()];
        let plan = match &node.content {
            RenderNodeContent::Frame(frame) => self.encode_frame(frame),
            RenderNodeContent::Item(item) => self.encode_source(item)?,
            RenderNodeContent::Scene { children } => self.encode_composite(children)?,
            RenderNodeContent::Effect(effect) => self.encode_effect(effect)?,
            RenderNodeContent::View { input, view } => {
                let input = self.encode_node(*input)?;
                let bounds = SurfaceRect::viewport(self.scene.composition_size);
                self.intern_node(RenderNodeKind::View { input, view: *view }, bounds)
            }
        };
        self.encoded_nodes[id.index()] = Some(plan);
        Ok(plan)
    }
}

impl RenderGraph {
    pub(super) fn build(
        scene: &RenderScene,
        identities: &mut NodeIdentityCache,
        shaders: &dyn ShaderInputs,
    ) -> Result<Self, RenderError> {
        let mut encoder = RenderGraphBuilder {
            identities,
            scene,
            shaders,
            output: RenderGraph::default(),
            encoded_nodes: vec![None; scene.nodes.len()],
            node_cache: HashMap::new(),
        };
        for node in &scene.roots {
            let root = encoder.encode_node(*node)?;
            encoder.output.roots.push(RenderRoot {
                layer: RenderLayer {
                    node: root,
                    blend_mode: scene.nodes[node.index()].blend_mode,
                },
                render_scale: scene.nodes[node.index()].render_scale,
            });
        }

        if encoder
            .output
            .nodes
            .iter()
            .any(|node| !node.bounds.is_valid())
        {
            return Err(RenderError::ResourceLimit(
                "render node has invalid logical bounds".into(),
            ));
        }

        encoder.identities.previous = encoder
            .node_cache
            .into_iter()
            .map(|(key, node)| (key, encoder.output.nodes[node.index()].identity))
            .collect();
        Ok(encoder.output)
    }
}

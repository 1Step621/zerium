//! Logical frame graph and its lowering to ordered surface work.
pub(crate) mod execution;
pub(crate) mod surfaces;

use std::{
    collections::HashMap,
    hash::{Hash, Hasher},
    sync::{Arc, Weak},
};

use zerium_core::{plugin::ComputeDispatchDimension, project::BlendMode};
use zerium_shader::{EffectShaderId, ImageBinding, ItemShaderId};

use crate::engine::{
    input::VisualFrame,
    processing::visual::scene::{
        BoundsContext, RenderEffect, RenderEffectPassKind, RenderError, RenderItem,
        RenderNodeContent, RenderScene, RenderSize, SceneNodeId, SurfaceRect,
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RenderNodeId(usize);

impl RenderNodeId {
    const fn index(self) -> usize {
        self.0
    }
}

/// A root occurrence preserves composition order even when its node is shared.
struct RenderRoot {
    layer: RenderLayer,
    render_scale: u32,
}

struct RenderLayer {
    node: RenderNodeId,
    blend_mode: BlendMode,
}

struct ImageInput {
    node: RenderNodeId,
    binding: ImageBinding,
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
        images: Vec<ImageInput>,
    },
    Frame {
        frame: Arc<VisualFrame>,
    },
    Composite {
        children: Vec<RenderLayer>,
    },
    View {
        input: RenderNodeId,
        view: crate::engine::processing::visual::scene::RenderView,
    },
    Pass {
        images: Vec<ImageInput>,
        pass: ShaderPass,
    },
}

struct ShaderPass {
    shader: EffectShaderId,
    kind: PassKind,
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

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub(crate) enum PassKind {
    Render,
    Compute {
        dispatch: [ComputeDispatchDimension; 3],
    },
}

#[derive(Default)]
struct RenderGraph {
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
        images: Vec<(ImageBinding, RenderNodeIdentity)>,
        properties: Arc<[u8]>,
    },
    Frame {
        frame: FrameIdentity,
    },
    Composite {
        children: Vec<(RenderNodeIdentity, BlendMode)>,
    },
    View {
        input: RenderNodeIdentity,
        view: [u32; 4],
    },
    Pass {
        images: Vec<(ImageBinding, RenderNodeIdentity)>,
        shader: EffectShaderId,
        properties: Arc<[u8]>,
        kind: PassKind,
        temporal: [u32; 4],
    },
}

impl RenderNodeKind {
    /// Keys are derived from the same definition that lowering consumes. Child
    /// identities keep equality independent of the size of dependency subtrees.
    fn key(&self, nodes: &[RenderNode]) -> NodeContentKey {
        let image_keys = |images: &[ImageInput]| {
            images
                .iter()
                .map(|image| (image.binding, nodes[image.node.index()].identity))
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
            Self::Frame { frame } => NodeContentKey::Frame {
                frame: FrameIdentity(Arc::downgrade(frame)),
            },
            Self::Composite { children } => NodeContentKey::Composite {
                children: children
                    .iter()
                    .map(|child| (nodes[child.node.index()].identity, child.blend_mode))
                    .collect(),
            },
            Self::View { input, view } => NodeContentKey::View {
                input: nodes[input.index()].identity,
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

struct PassInputs<'a> {
    input: RenderNodeId,
    source: RenderNodeId,
    capabilities: &'a [RenderNodeId],
}

struct RenderGraphBuilder<'a> {
    identities: &'a mut NodeIdentityCache,
    scene: &'a RenderScene,
    output: RenderGraph,
    encoded_nodes: Vec<Option<RenderNodeId>>,
    node_cache: HashMap<RenderNodeKey, RenderNodeId>,
}

impl RenderGraphBuilder<'_> {
    fn intern_node(&mut self, kind: RenderNodeKind, bounds: SurfaceRect) -> RenderNodeId {
        let key = (bounds.key(), kind.key(&self.output.nodes));
        if let Some(id) = self.node_cache.get(&key) {
            return *id;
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
        id
    }

    fn encode_source(&mut self, item: &RenderItem) -> Result<RenderNodeId, RenderError> {
        let mut images = Vec::with_capacity(item.inputs.len());
        let mut image_bounds = Vec::with_capacity(item.inputs.len());
        for (index, input) in item.inputs.iter().enumerate() {
            let node = self.encode_node(input.node)?;
            images.push(ImageInput {
                node,
                binding: ImageBinding::named(index),
            });
            image_bounds.push((input.id.clone(), self.output.nodes[node.index()].bounds));
        }
        let viewport = SurfaceRect::viewport(self.scene.composition_size);
        let bounds = item
            .output_bounds
            .evaluate(&BoundsContext {
                input: viewport,
                source: viewport,
                viewport,
                images: &image_bounds,
            })
            .map_err(|error| RenderError::Bounds {
                owner: format!("Item {:?}", item.shader),
                source: error,
            })?;
        let kind = RenderNodeKind::Item {
            shader: item.shader.clone(),
            properties: item.properties.as_slice().into(),
            images,
        };
        Ok(self.intern_node(kind, bounds))
    }

    fn encode_frame(&mut self, frame: &Arc<VisualFrame>) -> RenderNodeId {
        let bounds = SurfaceRect::viewport(RenderSize {
            width: frame.width,
            height: frame.height,
        });
        self.intern_node(
            RenderNodeKind::Frame {
                frame: frame.clone(),
            },
            bounds,
        )
    }

    fn transparent(&mut self, bounds: SurfaceRect) -> RenderNodeId {
        self.intern_node(RenderNodeKind::Transparent, bounds)
    }

    fn encode_effect(
        &mut self,
        input: Option<RenderNodeId>,
        effect: &RenderEffect,
    ) -> Result<RenderNodeId, RenderError> {
        let mut node = input.unwrap_or_else(|| self.transparent(SurfaceRect::EMPTY));
        let mut capabilities = Vec::with_capacity(effect.inputs.len());
        let mut image_bounds = Vec::with_capacity(effect.inputs.len());
        for input in &effect.inputs {
            let node = self.encode_node(input.node)?;
            capabilities.push(node);
            image_bounds.push((input.id.clone(), self.output.nodes[node.index()].bounds));
        }
        let mut temporal_inputs = Vec::new();
        if let Some(RenderEffectPassKind::Temporal(samples)) =
            effect.passes.first().map(|pass| &pass.kind)
        {
            for sample in samples {
                temporal_inputs.push((
                    sample
                        .input
                        .map(|input| self.encode_node(input))
                        .transpose()?,
                    sample.frame_offset,
                ));
            }
        }

        let basis = temporal_inputs
            .iter()
            .filter_map(|(input, _)| input.map(|id| self.output.nodes[id.index()].bounds))
            .filter(|bounds| !bounds.is_empty())
            .reduce(SurfaceRect::union)
            .unwrap_or(self.output.nodes[node.index()].bounds);
        let viewport = SurfaceRect::viewport(self.scene.composition_size);
        let pass_inputs = |input, source| PassInputs {
            input,
            source,
            capabilities: &capabilities,
        };
        let mut source = node;
        for pass in &effect.passes {
            let (input_bounds, source_bounds) = if let RenderEffectPassKind::Temporal(_) = pass.kind
            {
                (basis, basis)
            } else {
                (
                    self.output.nodes[node.index()].bounds,
                    self.output.nodes[source.index()].bounds,
                )
            };
            let bounds = pass
                .output_bounds
                .evaluate(&BoundsContext {
                    input: input_bounds,
                    source: source_bounds,
                    viewport,
                    images: &image_bounds,
                })
                .map_err(|error| RenderError::Bounds {
                    owner: format!("Effect pass {:?}", pass.shader),
                    source: error,
                })?;

            match &pass.kind {
                RenderEffectPassKind::Temporal(_) => {
                    let count = temporal_inputs.len() as u32;
                    let mut accumulation = self.transparent(bounds);
                    for (index, (input, offset)) in temporal_inputs.iter().enumerate() {
                        let input = input.unwrap_or_else(|| self.transparent(bounds));
                        let temporal = TemporalSample {
                            index: index as u32,
                            count,
                            frame_offset: offset.frames(self.scene.frame_rate) as f32,
                            progress: (index as f32 + 0.5) / count.max(1) as f32,
                        };
                        accumulation = self.encode_pass(
                            pass_inputs(input, accumulation),
                            pass,
                            PassKind::Render,
                            temporal,
                            bounds,
                        );
                    }

                    node = accumulation;
                    source = node;
                }

                RenderEffectPassKind::Render => {
                    node = self.encode_pass(
                        pass_inputs(node, source),
                        pass,
                        PassKind::Render,
                        TemporalSample::default(),
                        bounds,
                    )
                }
                RenderEffectPassKind::Compute(dispatch) => {
                    node = self.encode_pass(
                        pass_inputs(node, source),
                        pass,
                        PassKind::Compute {
                            dispatch: *dispatch,
                        },
                        TemporalSample::default(),
                        bounds,
                    )
                }
            }
        }

        Ok(node)
    }

    fn encode_pass(
        &mut self,
        inputs: PassInputs<'_>,
        pass: &crate::engine::processing::visual::scene::RenderEffectPass,
        kind: PassKind,
        temporal: TemporalSample,
        bounds: SurfaceRect,
    ) -> RenderNodeId {
        // Build a temporal pass's accumulated result before its next sample.
        // Otherwise recursive lowering keeps every sample alive at once.
        let mut images = vec![
            ImageInput {
                node: inputs.source,
                binding: ImageBinding::SOURCE,
            },
            ImageInput {
                node: inputs.input,
                binding: ImageBinding::INPUT,
            },
        ];
        images.extend(
            inputs
                .capabilities
                .iter()
                .enumerate()
                .map(|(index, &node)| ImageInput {
                    node,
                    binding: ImageBinding::named(index),
                }),
        );
        let pass = ShaderPass {
            shader: pass.shader.clone(),
            kind,
            properties: pass.properties.as_slice().into(),
            temporal,
        };
        self.intern_node(RenderNodeKind::Pass { images, pass }, bounds)
    }

    fn encode_composite(&mut self, children: &[SceneNodeId]) -> Result<RenderNodeId, RenderError> {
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
            .map(|child| self.output.nodes[child.node.index()].bounds)
            .filter(|bounds| !bounds.is_empty())
            .reduce(SurfaceRect::union)
            .unwrap_or(SurfaceRect::EMPTY);
        Ok(self.intern_node(RenderNodeKind::Composite { children }, bounds))
    }

    fn encode_node(&mut self, id: SceneNodeId) -> Result<RenderNodeId, RenderError> {
        if let Some(plan) = self.encoded_nodes[id.index()] {
            return Ok(plan);
        }

        let node = &self.scene.nodes[id.index()];
        let plan = match &node.content {
            RenderNodeContent::Frame(frame) => self.encode_frame(frame),
            RenderNodeContent::Item(item) => self.encode_source(item)?,
            RenderNodeContent::Scene { children } => self.encode_composite(children)?,
            RenderNodeContent::Effect { input, effect } => {
                let input = input.map(|input| self.encode_node(input)).transpose()?;
                self.encode_effect(input, effect)?
            }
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
    fn build(scene: &RenderScene, identities: &mut NodeIdentityCache) -> Result<Self, RenderError> {
        let mut encoder = RenderGraphBuilder {
            identities,
            scene,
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

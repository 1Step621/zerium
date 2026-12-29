//! Stream identity follows consumer edges, independently of shared image nodes.
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, OnceLock},
};

use zerium_core::project::{EffectInstanceId, ItemId};

use crate::engine::{
    input::{FrameRequest, VisualFrame},
    processing::visual::scene::{FrameInput, RenderError, RenderNode, SceneNodeId, TextureInputId},
};

/// A placed input and its sampling branch identify a consumer clock.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct FrameStreamKey {
    input: TextureInputId,
    branch: Vec<SamplingBranch>,
}

impl FrameStreamKey {
    /// A sequence can hold an arbitrary number of distinct frames until draw.
    fn is_sampled(&self) -> bool {
        self.branch.iter().any(|branch| branch.sequence)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct SamplingBranch {
    pub(crate) sequence: bool,
    pub(crate) path: Vec<ItemId>,
    pub(crate) effect: EffectInstanceId,
}

pub(crate) type SourceFrame = Option<FrameId>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct DemandId(usize);

#[derive(Clone, Copy)]
pub(crate) struct FrameId(usize);

/// Reusing an image always reuses its consumer dependencies, including aliases
/// that have no render node of their own.
#[derive(Clone, Copy)]
pub(crate) struct PlannedImage {
    node: Option<SceneNodeId>,
    demand: DemandId,
}

struct DemandEdge {
    image: DemandId,
    sampling: Option<SamplingBranch>,
}

#[derive(Default)]
pub(crate) struct ImageDemand {
    inputs: Vec<DemandEdge>,
    frames: Vec<FrameId>,
}

impl ImageDemand {
    pub(crate) fn input(&mut self, image: PlannedImage) -> Option<SceneNodeId> {
        self.dependency(image, None)
    }

    pub(crate) fn sample(
        &mut self,
        image: PlannedImage,
        sampling: SamplingBranch,
    ) -> Option<SceneNodeId> {
        self.dependency(image, Some(sampling))
    }

    fn dependency(
        &mut self,
        image: PlannedImage,
        sampling: Option<SamplingBranch>,
    ) -> Option<SceneNodeId> {
        self.inputs.push(DemandEdge {
            image: image.demand,
            sampling,
        });
        image.node
    }
}

#[derive(Default)]
pub(crate) struct FrameDemandGraph {
    images: Vec<ImageDemand>,
    sources: Vec<(TextureInputId, FrameRequest)>,
}

struct FrameBinding {
    stream: FrameStreamKey,
    request: FrameRequest,
    targets: Vec<FrameId>,
}

impl FrameDemandGraph {
    pub(crate) fn image(&mut self, node: Option<SceneNodeId>, inputs: ImageDemand) -> PlannedImage {
        PlannedImage {
            node,
            demand: self.push_demand(inputs),
        }
    }

    fn push_demand(&mut self, inputs: ImageDemand) -> DemandId {
        let demand = DemandId(self.images.len());
        self.images.push(inputs);
        demand
    }

    pub(crate) fn request(
        &mut self,
        owner: &mut ImageDemand,
        input: TextureInputId,
        request: FrameRequest,
    ) -> FrameId {
        let id = FrameId(self.sources.len());
        self.sources.push((input, request));
        owner.frames.push(id);
        id
    }

    fn bindings(
        &self,
        root: DemandId,
        max_depth: usize,
        max_samples: usize,
    ) -> Result<Vec<FrameBinding>, RenderError> {
        let mut pending = vec![(root, Vec::new())];
        let mut visited = HashSet::new();
        let mut requests = Vec::<FrameBinding>::new();
        let mut request_ids = HashMap::new();
        let mut samples = 0;
        while let Some((id, branch)) = pending.pop() {
            if !visited.insert((id, branch.clone())) {
                continue;
            }
            let image = &self.images[id.0];
            for &frame in &image.frames {
                let (input, request) = &self.sources[frame.0];
                let stream = FrameStreamKey {
                    input: input.clone(),
                    branch: branch.clone(),
                };
                let index = *request_ids
                    .entry((stream.clone(), request))
                    .or_insert_with(|| {
                        let index = requests.len();
                        requests.push(FrameBinding {
                            stream,
                            request: request.clone(),
                            targets: Vec::new(),
                        });
                        index
                    });
                requests[index].targets.push(frame);
            }
            for edge in image.inputs.iter().rev() {
                let mut branch = branch.clone();
                if let Some(sampling) = &edge.sampling {
                    branch.push(sampling.clone());
                    samples += 1;
                    if branch.len() > max_depth || samples > max_samples {
                        return Err(RenderError::ResourceLimit(
                            "frame demand exceeds temporal limits".into(),
                        ));
                    }
                }
                pending.push((edge.image, branch));
            }
        }
        // Decoder state follows source time, not graph traversal order. Stable
        // sorting preserves owner priority when shared requests coincide.
        requests.sort_by_key(|binding| binding.request.time);
        Ok(requests)
    }

    /// Plan and validate every consumer path before invoking any decoder.
    /// Frame slots have their own identity; they do not index render nodes.
    pub(crate) fn bind<E: From<RenderError>>(
        mut self,
        root: ImageDemand,
        nodes: Vec<RenderNode<SourceFrame>>,
        max_depth: usize,
        max_samples: usize,
        mut frame_for: impl FnMut(FrameStreamKey, FrameRequest) -> Result<Option<Arc<VisualFrame>>, E>,
    ) -> Result<Vec<RenderNode>, E> {
        let root = self.push_demand(root);
        let bindings = self.bindings(root, max_depth, max_samples)?;
        let mut frames = vec![None; self.sources.len()];
        for FrameBinding {
            stream,
            request,
            targets,
        } in bindings
        {
            let input = if stream.is_sampled() {
                Some(FrameInput::Sampled {
                    stream: Arc::new(stream),
                    request,
                })
            } else {
                frame_for(stream, request)?.map(FrameInput::Ready)
            };
            if let Some(frame) = input {
                for target in targets {
                    // All owners request the same source pixels. A ready owner
                    // can fill the shared node while the others retain demand.
                    frames[target.0].get_or_insert_with(|| frame.clone());
                }
            }
        }
        // Missing sources have stable pixel identity across evaluations too.
        static TRANSPARENT: OnceLock<Arc<VisualFrame>> = OnceLock::new();
        let transparent = TRANSPARENT.get_or_init(|| Arc::new(VisualFrame::rgba(1, 1, [0u8; 4])));
        Ok(nodes
            .into_iter()
            .map(|node| {
                node.map_frame(|source| {
                    source
                        .and_then(|id| frames[id.0].clone())
                        .unwrap_or_else(|| FrameInput::Ready(transparent.clone()))
                })
            })
            .collect())
    }
}

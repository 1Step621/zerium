mod error;
pub(crate) use error::RenderError;
mod composition;
mod demand;
mod geometry;
mod graph;
mod samples;

use std::sync::{Arc, atomic::AtomicBool};

use zerium_core::{
    plugin::{ComputeDispatchDimension, RenderResultView},
    project::{BlendMode, EffectInstanceId, ItemId, ProjectResolution, SampledProperties},
    property::PropertyCoord,
};
use zerium_shader::{EffectShaderId, ItemShaderId};

pub(crate) use self::{
    demand::FrameStreamKey,
    geometry::{BoundsContext, BoundsOperation, RasterGrid, ResolvedInput, SurfaceRect},
    samples::SampleFrames,
};
use crate::engine::input::{FrameRequest, RasterSize, VisualFrame};

/// Ordinary playback binds ready pixels. Sequence samples carry just enough
/// information to plan bounds and acquire pixels at their first GPU use.
#[derive(Clone)]
pub(crate) enum FrameInput {
    Ready(Arc<VisualFrame>),
    Sampled {
        stream: Arc<FrameStreamKey>,
        request: FrameRequest,
    },
}

impl FrameInput {
    pub(crate) fn size(&self) -> RenderSize {
        match self {
            Self::Ready(frame) => RenderSize {
                width: frame.width,
                height: frame.height,
            },
            Self::Sampled { request, .. } => {
                let RasterSize { width, height } = request.size();
                RenderSize { width, height }
            }
        }
    }
}

/// Identity of one texture input on a placed item or effect.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct TextureInputId {
    item_id: ItemId,
    effect_id: Option<EffectInstanceId>,
    input_id: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SceneNodeId(usize);

impl SceneNodeId {
    pub(crate) const fn index(self) -> usize {
        self.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct RenderSize {
    pub(crate) width: u32,
    pub(crate) height: u32,
}

impl RenderSize {
    pub(crate) fn checked_scale(self, scale: u32) -> Option<Self> {
        Some(Self {
            width: self.width.checked_mul(scale)?,
            height: self.height.checked_mul(scale)?,
        })
    }
}

impl From<RenderSize> for RasterSize {
    fn from(size: RenderSize) -> Self {
        Self {
            width: size.width,
            height: size.height,
        }
    }
}

impl From<ProjectResolution> for RenderSize {
    fn from(resolution: ProjectResolution) -> Self {
        Self {
            width: resolution.width(),
            height: resolution.height(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RenderItem {
    pub(crate) shader: ItemShaderId,
    pub(crate) inputs: Vec<RenderInput>,
    pub(crate) properties: Vec<u8>,
    pub(crate) output_bounds: Box<BoundsOperation>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RenderEffect {
    /// Requested only when the first pass uses the default input.
    pub(crate) upstream: Option<SceneNodeId>,
    pub(crate) passes: Vec<RenderEffectPass>,
    pub(crate) inputs: Vec<RenderInput>,
}

/// A named image in declaration order.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RenderInput {
    pub(crate) id: String,
    /// Missing samples are transparent and keep their place in the sequence.
    pub(crate) value: InputImage<Option<SceneNodeId>>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum InputImage<T> {
    Single(T),
    Sequence(Arc<[ImageSample<T>]>),
}

impl<T: Copy> InputImage<T> {
    pub(crate) fn nodes(&self) -> impl Iterator<Item = T> + '_ {
        let (single, samples) = match self {
            Self::Single(node) => (Some(*node), &[][..]),
            Self::Sequence(samples) => (None, samples.as_ref()),
        };
        single
            .into_iter()
            .chain(samples.iter().map(|sample| sample.input))
    }

    pub(crate) fn try_map<U>(
        &self,
        mut map: impl FnMut(T) -> Result<U, RenderError>,
    ) -> Result<InputImage<U>, RenderError> {
        Ok(match self {
            Self::Single(node) => InputImage::Single(map(*node)?),
            Self::Sequence(samples) => InputImage::Sequence(
                samples
                    .iter()
                    .map(|sample| {
                        Ok(ImageSample {
                            frame_offset: sample.frame_offset,
                            input: map(sample.input)?,
                        })
                    })
                    .collect::<Result<Arc<[_]>, RenderError>>()?,
            ),
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ImageSample<T> {
    pub(crate) frame_offset: f32,
    pub(crate) input: T,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum RenderEffectPass {
    Translate {
        input: Option<usize>,
        offset: Box<geometry::Translation>,
    },
    Shader {
        input: Option<usize>,
        pass: RenderShaderPass,
    },
    Reduce {
        sequence: usize,
        pass: RenderShaderPass,
    },
}

impl RenderEffectPass {
    pub(crate) fn shader_pass(&self) -> Option<&RenderShaderPass> {
        match self {
            Self::Shader { pass, .. } | Self::Reduce { pass, .. } => Some(pass),
            Self::Translate { .. } => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RenderShaderPass {
    pub(crate) shader: EffectShaderId,
    pub(crate) properties: Arc<[u8]>,
    pub(crate) kind: ShaderKind,
    pub(crate) output_bounds: Box<BoundsOperation>,
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub(crate) enum ShaderKind {
    Render,
    Compute {
        dispatch: [ComputeDispatchDimension; 3],
    },
}

/// View of a composition: position is its focal point, zoom is a scale factor,
/// and angle is the camera's clockwise rotation in degrees.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct RenderView {
    pub(crate) position: [f32; 2],
    pub(crate) zoom: f32,
    pub(crate) angle: f32,
}

impl Default for RenderView {
    fn default() -> Self {
        Self {
            position: [0.; 2],
            zoom: 1.,
            angle: 0.,
        }
    }
}

impl RenderView {
    fn from_properties(view: &RenderResultView, properties: &SampledProperties) -> Self {
        let value = |id: &str, index| {
            properties
                .get_at(id, PropertyCoord::new(0, index))
                .and_then(|value| value.as_f32())
                .expect("validated capture view property")
        };
        Self {
            position: [value(&view.position, 0), value(&view.position, 1)],
            zoom: value(&view.zoom, 0) / 100.,
            angle: value(&view.angle, 0),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum RenderNodeContent<F = FrameInput> {
    Item(RenderItem),
    Frame(F),
    Effect(RenderEffect),
    Scene {
        children: Vec<SceneNodeId>,
    },
    /// A finite image of a composition, sampled through a view.
    View {
        input: SceneNodeId,
        view: RenderView,
    },
}

/// A scene-linear compositing node. Scene-instance effects depend on the
/// completed `Scene` image and run once after all children are blended.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RenderNode<F = FrameInput> {
    pub(crate) content: RenderNodeContent<F>,
    /// Resolved once from this node and all of its input requirements.
    pub(crate) render_scale: u32,
    /// Used only when this completed node is composited into its parent scene.
    pub(crate) blend_mode: BlendMode,
}

impl<F> RenderNode<F> {
    fn map_frame<G>(self, map: impl FnOnce(F) -> G) -> RenderNode<G> {
        let content = match self.content {
            RenderNodeContent::Frame(frame) => RenderNodeContent::Frame(map(frame)),
            RenderNodeContent::Item(item) => RenderNodeContent::Item(item),
            RenderNodeContent::Effect(effect) => RenderNodeContent::Effect(effect),
            RenderNodeContent::Scene { children } => RenderNodeContent::Scene { children },
            RenderNodeContent::View { input, view } => RenderNodeContent::View { input, view },
        };
        RenderNode {
            content,
            render_scale: self.render_scale,
            blend_mode: self.blend_mode,
        }
    }
}

pub(crate) struct RenderScene {
    pub(crate) cancelled: Arc<AtomicBool>,
    pub(crate) size: RenderSize,
    pub(crate) composition_size: RenderSize,
    pub(crate) background: [f32; 4],
    pub(crate) nodes: Vec<RenderNode>,
    pub(crate) roots: Vec<SceneNodeId>,
}

impl RenderScene {
    pub(crate) fn has_samples(&self) -> bool {
        self.nodes.iter().any(|node| {
            matches!(
                node.content,
                RenderNodeContent::Frame(FrameInput::Sampled { .. })
            )
        })
    }

    fn from_graph(
        size: RenderSize,
        composition_size: RenderSize,
        nodes: Vec<RenderNode>,
        roots: Vec<SceneNodeId>,
    ) -> Self {
        Self {
            size,
            composition_size,
            cancelled: Arc::default(),
            background: [0.008, 0.006, 0.005, 1.],
            nodes,
            roots,
        }
    }
}

impl From<zerium_shader::ShaderError> for RenderError {
    fn from(error: zerium_shader::ShaderError) -> Self {
        Self::Backend(error.to_string())
    }
}

mod error;
pub(crate) use error::RenderError;
mod composition;
mod demand;
mod geometry;
mod graph;

use std::sync::Arc;

use zerium_core::{
    plugin::{ComputeDispatchDimension, RenderResultView},
    project::{BlendMode, EffectInstanceId, ItemId, ProjectResolution, SampledProperties},
    property::PropertyCoord,
    time::{FrameRate, Time},
};
use zerium_shader::{EffectShaderId, ItemShaderId};

pub(crate) use self::{
    demand::FrameStreamKey,
    geometry::{BoundsContext, BoundsOperation, RasterGrid, SurfaceRect},
};
use crate::engine::input::{RasterSize, VisualFrame};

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
    pub(crate) passes: Vec<RenderEffectPass>,
    pub(crate) inputs: Vec<RenderInput>,
}

/// A resolved texture input keeps its shader name and scene node together.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RenderInput {
    pub(crate) id: String,
    pub(crate) node: SceneNodeId,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RenderTemporalSample {
    pub(crate) frame_offset: Time,
    /// A missing node is an intentionally transparent sample at a clip boundary.
    pub(crate) input: Option<SceneNodeId>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum RenderEffectPass {
    Translate(Box<geometry::Translation>),
    Shader(RenderShaderPass),
}

impl RenderEffectPass {
    pub(crate) fn shader_pass(&self) -> Option<&RenderShaderPass> {
        match self {
            Self::Shader(pass) => Some(pass),
            Self::Translate(_) => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RenderShaderPass {
    pub(crate) shader: EffectShaderId,
    pub(crate) properties: Arc<[u8]>,
    pub(crate) kind: RenderEffectPassKind,
    pub(crate) output_bounds: Box<BoundsOperation>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum RenderEffectPassKind {
    Render,
    Compute([ComputeDispatchDimension; 3]),
    Temporal(Vec<RenderTemporalSample>),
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
pub(crate) enum RenderNodeContent<F = Arc<VisualFrame>> {
    Item(RenderItem),
    Frame(F),
    /// A shader stage depends on its requested upstream image. Temporal
    /// reductions have sampled inputs instead; pure samples alias an existing node.
    Effect {
        input: Option<SceneNodeId>,
        effect: RenderEffect,
    },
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
pub(crate) struct RenderNode<F = Arc<VisualFrame>> {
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
            RenderNodeContent::Effect { input, effect } => {
                RenderNodeContent::Effect { input, effect }
            }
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

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RenderScene {
    pub(crate) frame_rate: FrameRate,
    pub(crate) size: RenderSize,
    pub(crate) composition_size: RenderSize,
    pub(crate) background: [f32; 4],
    pub(crate) nodes: Vec<RenderNode>,
    pub(crate) roots: Vec<SceneNodeId>,
}

impl RenderScene {
    pub(crate) fn from_graph(
        size: RenderSize,
        composition_size: RenderSize,
        nodes: Vec<RenderNode>,
        roots: Vec<SceneNodeId>,
        frame_rate: FrameRate,
    ) -> Self {
        Self {
            frame_rate,
            size,
            composition_size,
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

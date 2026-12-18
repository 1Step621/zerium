use std::{collections::HashMap, sync::Arc};

use zerium_core::{
    media::MediaMetadataCache,
    plugin::{EffectPassSchema, TextureInput},
    project::{
        BlendMode, CalculationDiagnostic, EffectInstance, EffectInstanceId, ItemId,
        ProjectResolution, RenderEvaluation, RenderPlacement, RenderPropertyTarget,
        ResolvedRenderProperties, SampledProperties, TimelineItemKind, TimelineSnapshot,
    },
    property::PropertyCoord,
    time::Time,
};
use zerium_shader::{EffectShaderId, ItemShaderId};

use crate::engine::{
    input::{FrameRequest, RasterSize, VisualFrame},
    processing::{
        CalculationPolicy,
        visual::scene::{
            DecodeStreamKey, RenderEffect, RenderEffectPass, RenderEffectPassKind, RenderError,
            RenderInput, RenderItem, RenderNode, RenderNodeContent, RenderScene, RenderSize,
            RenderTemporalSample, RenderView, SceneNodeId, TextureInputId,
            composition::{CaptureDefinition, SceneCompositionPlan},
            demand::{ImageDemand, MediaDemandGraph, PlannedImage, SamplingBranch, SourceFrame},
            geometry::BoundsOperation,
            text::{TextFrameCache, TextSignature},
        },
    },
};

const MAX_TEMPORAL_DEPTH: usize = 4;
const MAX_TEMPORAL_SAMPLES: usize = 4_096;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum ImageStage {
    Output,
    BeforeEffect(EffectInstanceId),
}

/// An image's semantic request. Time is local to the target, never an offset
/// from the playhead. Decoder scheduling is deliberately absent from its key.
/// Its interval is always the target's own stretched duration, without clipping
/// by ancestors; normal output is gated at each composition boundary.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct ImageRequest {
    path: Vec<ItemId>,
    stage: ImageStage,
    time: Time,
    scale: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct StageLimit {
    path: Vec<ItemId>,
    before: EffectInstanceId,
}

#[derive(Clone, Default)]
struct RenderContext {
    temporal_depth: usize,
    limits: Vec<StageLimit>,
}

impl RenderContext {
    fn for_sampling(&self, path: &[ItemId], effect: EffectInstanceId) -> Result<Self, RenderError> {
        if self.temporal_depth >= MAX_TEMPORAL_DEPTH {
            return Err(RenderError::ResourceLimit(format!(
                "temporal effect depth exceeds {MAX_TEMPORAL_DEPTH}"
            )));
        }
        let mut sampled = self.clone();
        sampled.temporal_depth += 1;
        if let Some(limit) = sampled.limits.iter_mut().find(|limit| limit.path == path) {
            limit.before = effect;
        } else {
            sampled.limits.push(StageLimit {
                path: path.to_vec(),
                before: effect,
            });
        }
        Ok(sampled)
    }
}

enum ImageState {
    Resolving,
    Planned(PlannedImage),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct CompositionKey {
    path: Vec<ItemId>,
    time: Time,
    limits: Vec<StageLimit>,
}

/// An item's or effect's texture inputs and their shared property values.
struct InputSource<'a> {
    item_id: ItemId,
    effect_id: Option<EffectInstanceId>,
    inputs: &'a [TextureInput],
    properties: &'a SampledProperties,
    playback: zerium_core::media::MediaPlayback,
    label: &'a str,
}

impl<'a> InputSource<'a> {
    fn item(placement: &'a RenderPlacement, properties: &'a SampledProperties) -> Self {
        let schema = placement
            .source()
            .schema()
            .expect("renderable item has a schema");
        Self {
            item_id: placement.runtime_id(),
            effect_id: None,
            inputs: schema.inputs(),
            properties,
            playback: placement.playback(),
            label: schema.label(),
        }
    }

    fn effect(
        item_id: ItemId,
        effect: &'a EffectInstance,
        properties: &'a SampledProperties,
        playback: zerium_core::media::MediaPlayback,
    ) -> Self {
        let schema = effect.schema();
        Self {
            item_id,
            effect_id: Some(effect.id()),
            inputs: schema.inputs(),
            properties,
            playback,
            label: schema.label(),
        }
    }

    fn media_request(
        &self,
        input: &TextureInput,
        local_time: Time,
        metadata: &MediaMetadataCache,
        size: RasterSize,
    ) -> Option<FrameRequest> {
        let asset = input
            .media_source()?
            .asset(metadata, |id| self.properties.get(id))?;
        let playback = self.playback;
        FrameRequest::new(asset, playback, local_time, size)
    }

    /// The media capability declares its placement; the source decides how many
    /// of the requested pixels it can produce.
    fn media_raster_size(
        &self,
        input: &TextureInput,
        target_size: RenderSize,
        composition_size: RenderSize,
    ) -> RenderSize {
        let TextureInput::Media {
            placement: Some(placement),
            ..
        } = input
        else {
            return target_size;
        };
        let displayed = [0, 1].map(|index| {
            self.properties
                .get_at(&placement.size, PropertyCoord::new(0, index))
                .and_then(|value| value.as_number())
                .unwrap_or(0.)
        });
        let dimension = |displayed: f64, target: u32, composition: u32| {
            let needed = (displayed * f64::from(target) / f64::from(composition.max(1))).ceil();
            if needed.is_finite() && needed > 0. {
                target.max(needed.min(f64::from(ProjectResolution::MAX_DIMENSION)) as u32)
            } else {
                target
            }
        };
        RenderSize {
            width: dimension(displayed[0], target_size.width, composition_size.width),
            height: dimension(displayed[1], target_size.height, composition_size.height),
        }
    }
}

/// Resolves only the property stages and images reached from an output request.
struct SceneGraphBuilder<'a> {
    timeline: &'a TimelineSnapshot,
    evaluation: RenderEvaluation<'a>,
    calculation_policy: CalculationPolicy,
    size: RenderSize,
    nodes: Vec<RenderNode<SourceFrame>>,
    properties: HashMap<(Vec<ItemId>, Time, RenderPropertyTarget), Arc<ResolvedRenderProperties>>,
    compositions: HashMap<CompositionKey, Arc<SceneCompositionPlan>>,
    node_cache: HashMap<(ImageRequest, Vec<StageLimit>), ImageState>,
    demands: MediaDemandGraph,
    samples_remaining: usize,
    text: &'a mut TextFrameCache,
}

/// Reuse fonts and text rasters across evaluations by the same consumer.
pub(crate) struct SceneEvaluator {
    text: TextFrameCache,
    calculation_policy: CalculationPolicy,
}

impl SceneEvaluator {
    pub(crate) fn new(calculation_policy: CalculationPolicy) -> Self {
        Self {
            text: TextFrameCache::new(),
            calculation_policy,
        }
    }

    pub(crate) fn evaluate<E: From<RenderError>>(
        &mut self,
        timeline: &TimelineSnapshot,
        time: Time,
        size: RenderSize,
        media: impl FnMut(DecodeStreamKey, FrameRequest) -> Result<Option<Arc<VisualFrame>>, E>,
    ) -> Result<RenderScene, E> {
        let mut builder = SceneGraphBuilder {
            timeline,
            evaluation: timeline.render_evaluation(),
            calculation_policy: self.calculation_policy,
            size,
            nodes: Vec::new(),
            properties: HashMap::new(),
            compositions: HashMap::new(),
            node_cache: HashMap::new(),
            demands: MediaDemandGraph::default(),
            samples_remaining: MAX_TEMPORAL_SAMPLES,
            text: &mut self.text,
        };
        let context = RenderContext::default();
        let composition = builder
            .composition(&[], time, &context)?
            .expect("root composition exists");
        let mut demand = ImageDemand::default();
        let roots =
            builder.render_nodes(composition.normal_nodes(), time, 1, &context, &mut demand)?;
        Ok(RenderScene::from_graph(
            size,
            RenderSize::from(timeline.resolution()),
            builder.demands.bind(
                demand,
                builder.nodes,
                MAX_TEMPORAL_DEPTH,
                MAX_TEMPORAL_SAMPLES,
                media,
            )?,
            roots,
            timeline.frame_rate(),
        ))
    }
}

impl SceneGraphBuilder<'_> {
    fn check_diagnostics(
        &self,
        path: &[ItemId],
        time: Time,
        diagnostics: &[CalculationDiagnostic],
    ) -> Result<(), RenderError> {
        if let (CalculationPolicy::Report, Some(error)) =
            (self.calculation_policy, diagnostics.first())
        {
            return Err(RenderError::Calculation {
                frame_rate: self.timeline.frame_rate(),
                time,
                path: path.to_vec(),
                diagnostic: Box::new(error.clone()),
            });
        }
        Ok(())
    }

    fn properties(
        &mut self,
        path: &[ItemId],
        time: Time,
        target: RenderPropertyTarget,
    ) -> Result<Arc<ResolvedRenderProperties>, RenderError> {
        let key = (path.to_vec(), time, target);
        let resolved = self
            .properties
            .entry(key)
            .or_insert_with(|| {
                Arc::new(
                    self.evaluation
                        .properties(path, time, target)
                        .expect("requested placement exists"),
                )
            })
            .clone();
        self.check_diagnostics(path, time, &resolved.diagnostics)?;
        Ok(resolved)
    }

    fn composition(
        &mut self,
        path: &[ItemId],
        time: Time,
        context: &RenderContext,
    ) -> Result<Option<Arc<SceneCompositionPlan>>, RenderError> {
        let key = CompositionKey {
            path: path.to_vec(),
            time,
            limits: context.limits.clone(),
        };
        if let Some(plan) = self.compositions.get(&key) {
            return Ok(Some(plan.clone()));
        }
        let Some(placements) = self.evaluation.composition(path, time) else {
            return Ok(None);
        };
        let mut captures = Vec::new();
        for placement in &placements {
            let before = context
                .limits
                .iter()
                .find(|l| l.path == placement.path())
                .map(|l| l.before);
            let source = placement.source();
            let end = before.map_or(source.effects().len(), |id| {
                source
                    .effects()
                    .iter()
                    .position(|effect| effect.id() == id)
                    .expect("capture boundary exists")
            });
            let owners = source
                .schema()
                .map(|schema| (None, schema.inputs()))
                .into_iter()
                .chain(
                    source.effects()[..end]
                        .iter()
                        .map(|effect| (Some(effect.id()), effect.schema().inputs())),
                );
            for (effect, inputs) in owners {
                if !inputs
                    .iter()
                    .any(|input| matches!(input, TextureInput::RenderResult { .. }))
                {
                    continue;
                }
                let resolved = self.properties(
                    placement.path(),
                    time,
                    RenderPropertyTarget::CaptureTopology { effect },
                )?;
                captures.extend(inputs.iter().filter_map(|input| {
                    CaptureDefinition::resolve(
                        placement.runtime_id(),
                        effect,
                        placement.local_layer(),
                        input,
                        resolved.values(),
                    )
                }));
            }
        }
        let plan = Arc::new(SceneCompositionPlan::new(placements, captures));
        self.compositions.insert(key, plan.clone());
        Ok(Some(plan))
    }

    fn render_nodes(
        &mut self,
        nodes: &[Arc<RenderPlacement>],
        time: Time,
        scale: u32,
        context: &RenderContext,
        demand: &mut ImageDemand,
    ) -> Result<Vec<SceneNodeId>, RenderError> {
        let mut children = Vec::new();
        for placement in nodes {
            let request = ImageRequest {
                path: placement.path().to_vec(),
                stage: ImageStage::Output,
                time: placement.local_time(time),
                scale,
            };
            if let Some(id) = demand.input(self.image(request, context)?) {
                children.push(id);
            }
        }
        Ok(children)
    }

    fn image(
        &mut self,
        request: ImageRequest,
        context: &RenderContext,
    ) -> Result<PlannedImage, RenderError> {
        let key = (request.clone(), context.limits.clone());
        match self.node_cache.get(&key) {
            Some(ImageState::Planned(image)) => return Ok(*image),
            Some(ImageState::Resolving) => {
                return Err(RenderError::ResourceLimit("cyclic image dependency".into()));
            }
            None => {}
        }
        self.node_cache.insert(key.clone(), ImageState::Resolving);
        let mut demand = ImageDemand::default();
        let node = self.resolve_image(&request, context, &mut demand)?;
        let image = self.demands.image(node, demand);
        self.node_cache.insert(key, ImageState::Planned(image));
        Ok(image)
    }

    fn resolve_image(
        &mut self,
        request: &ImageRequest,
        context: &RenderContext,
        demand: &mut ImageDemand,
    ) -> Result<Option<SceneNodeId>, RenderError> {
        let Some(placement) = self.evaluation.placement(&request.path) else {
            return Ok(None);
        };
        let time = placement.global_time(request.time);
        if !placement.contains(time) {
            return Ok(None);
        }
        let effects = placement.source().effects();
        let mut end = match request.stage {
            ImageStage::Output => effects.len(),
            ImageStage::BeforeEffect(id) => effects
                .iter()
                .position(|e| e.id() == id)
                .expect("effect boundary exists"),
        };
        if let Some(limit) = context.limits.iter().find(|l| l.path == request.path) {
            end = end.min(
                effects
                    .iter()
                    .position(|e| e.id() == limit.before)
                    .expect("inherited effect boundary exists"),
            );
        }
        match effects[..end].last() {
            Some(effect) => self.effect_image(&placement, effect, request, context, demand),
            None => self.source_image(&placement, request, context, demand),
        }
    }

    fn effect_image(
        &mut self,
        placement: &RenderPlacement,
        effect: &EffectInstance,
        request: &ImageRequest,
        context: &RenderContext,
        demand: &mut ImageDemand,
    ) -> Result<Option<SceneNodeId>, RenderError> {
        let time = placement.global_time(request.time);
        let resolved = self.properties(
            &request.path,
            time,
            RenderPropertyTarget::Effect(effect.id()),
        )?;
        let values = resolved.values();
        let schema = effect.schema();
        let scale = request.scale.max(schema.render().scale());
        let mut upstream = request.clone();
        upstream.stage = ImageStage::BeforeEffect(effect.id());
        upstream.scale = scale;
        let mut passes = Vec::new();
        let first = schema.render().passes().first();
        let input = match first {
            Some(EffectPassSchema::Sample { sampling }) => {
                let sample_time = sampling
                    .sample_time(
                        values,
                        request.time,
                        placement.source().duration(),
                        self.timeline.frame_rate(),
                    )
                    .ok_or_else(|| RenderError::Backend("invalid source sample time".into()))?;
                let sampled_context = context.for_sampling(&request.path, effect.id())?;
                let input = self.sample_image(
                    &upstream,
                    sample_time,
                    effect.id(),
                    &sampled_context,
                    demand,
                )?;
                // A pure sample is an alias, with no logical effect node or shader ABI.
                if schema.render().passes().len() == 1 {
                    return Ok(input);
                }
                input
            }
            Some(EffectPassSchema::Temporal { .. }) => None,
            _ => demand.input(self.image(upstream.clone(), context)?),
        };
        let properties = resolved.pack().ok_or_else(|| {
            RenderError::Backend(format!(
                "Failed to pack properties for effect '{}'",
                schema.id()
            ))
        })?;
        for (pass_index, pass) in schema.render().passes().iter().enumerate() {
            let (kind, bounds, overrides) = match pass {
                EffectPassSchema::Sample { .. } => continue,
                EffectPassSchema::Render {
                    bounds, overrides, ..
                } => (RenderEffectPassKind::Render, bounds, overrides),
                EffectPassSchema::Compute {
                    dispatch,
                    bounds,
                    overrides,
                    ..
                } => (RenderEffectPassKind::Compute(*dispatch), bounds, overrides),
                EffectPassSchema::Temporal {
                    sampling,
                    bounds,
                    overrides,
                    ..
                } => {
                    let times = sampling
                        .sample_times(values, request.time, self.timeline.frame_rate())
                        .ok_or_else(|| {
                            RenderError::Backend("invalid temporal source times".into())
                        })?;
                    (
                        RenderEffectPassKind::Temporal(self.sample_images(
                            &upstream,
                            effect.id(),
                            &times,
                            context,
                            demand,
                        )?),
                        bounds,
                        overrides,
                    )
                }
            };
            passes.push(RenderEffectPass {
                shader: EffectShaderId::plugin_pass(effect.plugin_id(), schema.id(), pass_index),
                properties: properties.clone(),
                kind,
                output_bounds: BoundsOperation::from_schema(bounds, values, overrides),
            });
        }
        let inputs = self.render_inputs(
            InputSource::effect(placement.runtime_id(), effect, values, placement.playback()),
            placement,
            time,
            context,
            scale,
            demand,
        )?;
        let id = self.push_node(
            RenderNodeContent::Effect {
                input,
                effect: RenderEffect { passes, inputs },
            },
            scale,
            placement.source().blend_mode(),
        );
        Ok(Some(id))
    }

    fn source_image(
        &mut self,
        placement: &RenderPlacement,
        request: &ImageRequest,
        context: &RenderContext,
        demand: &mut ImageDemand,
    ) -> Result<Option<SceneNodeId>, RenderError> {
        let time = placement.global_time(request.time);
        let content = match placement.source().kind() {
            TimelineItemKind::Plugin { plugin_id, schema } => {
                let Some(render) = schema.render() else {
                    return Ok(None);
                };
                let resolved = self.properties(&request.path, time, RenderPropertyTarget::Item)?;
                let values = resolved.values();
                let inputs = self.render_inputs(
                    InputSource::item(placement, values),
                    placement,
                    time,
                    context,
                    request.scale,
                    demand,
                )?;
                RenderNodeContent::Item(RenderItem {
                    shader: ItemShaderId::plugin_item(plugin_id, schema.id()),
                    inputs,
                    properties: resolved.pack().ok_or_else(|| {
                        RenderError::Backend(format!(
                            "Failed to pack properties for item '{}'",
                            schema.id()
                        ))
                    })?,
                    output_bounds: BoundsOperation::from_schema(
                        render.bounds(),
                        values,
                        &Default::default(),
                    ),
                })
            }
            TimelineItemKind::Scene { .. } => {
                let composition = self
                    .composition(&request.path, time, context)?
                    .expect("scene composition exists");
                let children = self.render_nodes(
                    composition.normal_nodes(),
                    time,
                    request.scale,
                    context,
                    demand,
                )?;
                RenderNodeContent::Scene { children }
            }
        };
        Ok(Some(self.push_node(
            content,
            request.scale,
            placement.source().blend_mode(),
        )))
    }

    fn sample_images(
        &mut self,
        upstream: &ImageRequest,
        effect: EffectInstanceId,
        times: &[Time],
        context: &RenderContext,
        demand: &mut ImageDemand,
    ) -> Result<Vec<RenderTemporalSample>, RenderError> {
        let sample_context = context.for_sampling(&upstream.path, effect)?;
        let mut samples = Vec::with_capacity(times.len());
        for &time in times {
            samples.push(RenderTemporalSample {
                frame_offset: time - upstream.time,
                input: self.sample_image(upstream, time, effect, &sample_context, demand)?,
            });
        }
        Ok(samples)
    }

    fn sample_image(
        &mut self,
        upstream: &ImageRequest,
        time: Time,
        effect: EffectInstanceId,
        context: &RenderContext,
        demand: &mut ImageDemand,
    ) -> Result<Option<SceneNodeId>, RenderError> {
        self.samples_remaining = self.samples_remaining.checked_sub(1).ok_or_else(|| {
            RenderError::ResourceLimit(format!(
                "render graph exceeds {MAX_TEMPORAL_SAMPLES} temporal samples"
            ))
        })?;
        let mut request = upstream.clone();
        request.time = time;
        Ok(demand.sample(
            self.image(request, context)?,
            SamplingBranch {
                path: upstream.path.clone(),
                effect,
            },
        ))
    }

    fn scaled_size(&self, scale: u32) -> Result<RenderSize, RenderError> {
        self.size
            .checked_scale(scale)
            .ok_or_else(|| RenderError::ResourceLimit("render size overflows".into()))
    }

    fn content_scale(&self, content: &RenderNodeContent<SourceFrame>) -> u32 {
        let scale_for = |id: SceneNodeId| self.nodes[id.index()].render_scale;
        match content {
            RenderNodeContent::Item(item) => item
                .inputs
                .iter()
                .map(|input| scale_for(input.node))
                .fold(1, u32::max),
            RenderNodeContent::Scene { children } => {
                children.iter().copied().map(scale_for).fold(1, u32::max)
            }
            RenderNodeContent::Effect { input, effect } => input
                .iter()
                .copied()
                .chain(effect.inputs.iter().map(|input| input.node))
                .chain(
                    effect
                        .passes
                        .iter()
                        .filter_map(|pass| match &pass.kind {
                            RenderEffectPassKind::Temporal(samples) => Some(samples),
                            _ => None,
                        })
                        .flatten()
                        .filter_map(|sample| sample.input),
                )
                .map(scale_for)
                .fold(1, u32::max),
            RenderNodeContent::Frame(_) => 1,
            RenderNodeContent::View { input, .. } => scale_for(*input).max(1),
        }
    }

    fn push_node(
        &mut self,
        content: RenderNodeContent<SourceFrame>,
        minimum_scale: u32,
        blend_mode: BlendMode,
    ) -> SceneNodeId {
        let render_scale = minimum_scale.max(self.content_scale(&content));
        let id = SceneNodeId(self.nodes.len());
        self.nodes.push(RenderNode {
            content,
            render_scale,
            blend_mode,
        });
        id
    }

    fn render_inputs(
        &mut self,
        source: InputSource<'_>,
        placement: &RenderPlacement,
        time: Time,
        context: &RenderContext,
        scale: u32,
        demand: &mut ImageDemand,
    ) -> Result<Vec<RenderInput>, RenderError> {
        let target_size = self.scaled_size(scale)?;
        let mut inputs = Vec::with_capacity(source.inputs.len());
        for capability in source.inputs {
            let texture_input = || TextureInputId {
                item_id: source.item_id,
                effect_id: source.effect_id,
                input_id: capability.id().to_owned(),
            };
            let input = match capability {
                TextureInput::Media { .. } => {
                    let size = source.media_raster_size(
                        capability,
                        target_size,
                        RenderSize::from(self.timeline.resolution()),
                    );
                    let request = source.media_request(
                        capability,
                        placement.local_time(time),
                        self.timeline.media_cache(),
                        RasterSize {
                            max_width: size.width,
                            max_height: size.height,
                        },
                    );
                    let frame = match request {
                        Some(request) => self.demands.media(demand, texture_input(), request),
                        None => SourceFrame::Empty,
                    };
                    self.push_node(RenderNodeContent::Frame(frame), 1, BlendMode::Normal)
                }
                TextureInput::Text { .. } | TextureInput::Number { .. } => {
                    let signature = TextSignature::new(
                        capability,
                        source.properties,
                        source.label,
                        target_size,
                        RenderSize::from(self.timeline.resolution()),
                    )?;
                    let frame = self.text.frame_for(signature)?;
                    self.push_node(
                        RenderNodeContent::Frame(SourceFrame::Ready(frame)),
                        1,
                        BlendMode::Normal,
                    )
                }
                TextureInput::RenderResult { view, .. } => {
                    let scope = placement.scope();
                    let composition = self
                        .composition(scope, time, context)?
                        .expect("capture composition exists");
                    let children = self.render_nodes(
                        composition.captured_nodes(&texture_input()),
                        time,
                        scale,
                        context,
                        demand,
                    )?;
                    let input = self.push_node(
                        RenderNodeContent::Scene { children },
                        scale,
                        BlendMode::Normal,
                    );
                    view.as_ref().map_or(input, |view| {
                        let view = RenderView::from_properties(view, source.properties);
                        self.push_node(
                            RenderNodeContent::View { input, view },
                            1,
                            BlendMode::Normal,
                        )
                    })
                }
            };
            inputs.push(RenderInput {
                id: capability.id().to_owned(),
                node: input,
            });
        }
        Ok(inputs)
    }
}

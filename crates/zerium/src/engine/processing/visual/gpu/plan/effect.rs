//! Resolve pass inputs, then lower each shader invocation to an ordinary graph node.
use zerium_shader::{ImageBinding, ImageRead};

use super::{
    BoundImage, PlacedNode, RenderGraphBuilder, RenderNodeKind, ShaderPass, TemporalSample,
};
use crate::engine::processing::visual::scene::{
    BoundsContext, InputImage, RenderEffect, RenderEffectPass, RenderError, RenderShaderPass,
    SurfaceRect,
};

/// Bounds and named dependencies are shared by every invocation of a pass.
struct PreparedPass<'a> {
    definition: &'a RenderShaderPass,
    bounds: SurfaceRect,
    named: Vec<BoundImage<PlacedNode>>,
    reads: &'a [ImageRead],
}

impl<'graph> RenderGraphBuilder<'graph> {
    pub(super) fn encode_effect(
        &mut self,
        effect: &RenderEffect,
    ) -> Result<PlacedNode, RenderError> {
        let named = self.resolve_inputs(&effect.inputs)?;
        let viewport = SurfaceRect::viewport(self.scene.composition_size);
        let context = |input, source| BoundsContext {
            input,
            source,
            viewport,
            images: &named,
        };
        let mut previous = None;
        let mut source = None;
        for step in &effect.passes {
            let mut single = |slot: Option<usize>| -> Result<_, RenderError> {
                let input = match (slot, previous) {
                    (Some(slot), _) => {
                        let InputImage::Single(node) = named[slot].value else {
                            unreachable!("validated single input")
                        };
                        node
                    }
                    (None, Some(node)) => node,
                    (None, None) => self.encode_input(effect.upstream)?,
                };
                let original = *source.get_or_insert(input);
                let bounds = context(
                    input.bounds(&self.output.nodes),
                    original.bounds(&self.output.nodes),
                );
                Ok((input, original, bounds))
            };
            previous = Some(match step {
                RenderEffectPass::Translate { input, offset } => {
                    let (mut node, _, bounds) = single(*input)?;
                    let [dx, dy] =
                        offset
                            .evaluate(&bounds)
                            .map_err(|source| RenderError::Bounds {
                                owner: "Translation".into(),
                                source,
                            })?;
                    node.offset[0] += dx;
                    node.offset[1] += dy;
                    if !node.bounds(&self.output.nodes).is_valid() {
                        return Err(RenderError::ResourceLimit(
                            "invalid translated bounds".into(),
                        ));
                    }
                    node
                }
                RenderEffectPass::Shader { input, pass } => {
                    let (node, original, bounds) = single(*input)?;
                    let pass = self.prepare_pass(pass, bounds)?;
                    self.encode_pass(&pass, node, original, TemporalSample::default())
                }
                RenderEffectPass::Reduce { sequence, pass } => {
                    let sequence = &named[*sequence];
                    let InputImage::Sequence(samples) = &sequence.value else {
                        unreachable!("validated sequence input")
                    };
                    let pass =
                        self.prepare_pass(pass, context(sequence.bounds, sequence.bounds))?;
                    let count = samples.len() as u32;
                    let mut accumulation = self.transparent(pass.bounds);
                    for (index, sample) in samples.iter().enumerate() {
                        let temporal = TemporalSample {
                            index: index as u32,
                            count,
                            frame_offset: sample.frame_offset,
                            progress: (index as f32 + 0.5) / count as f32,
                        };
                        accumulation =
                            self.encode_pass(&pass, sample.input, accumulation, temporal);
                    }
                    source = Some(accumulation);
                    accumulation
                }
            });
        }
        Ok(previous.expect("nonempty effect"))
    }

    fn prepare_pass<'a>(
        &self,
        definition: &'a RenderShaderPass,
        context: BoundsContext<'_, PlacedNode>,
    ) -> Result<PreparedPass<'a>, RenderError>
    where
        'graph: 'a,
    {
        let bounds = definition
            .output_bounds
            .evaluate(&context)
            .map_err(|source| RenderError::Bounds {
                owner: format!("Effect pass {:?}", definition.shader),
                source,
            })?;
        let reads = self.shaders.effect_inputs(&definition.shader);
        let named = super::named_images(context.images, reads);
        Ok(PreparedPass {
            definition,
            bounds,
            named,
            reads,
        })
    }

    fn encode_pass(
        &mut self,
        prepared: &PreparedPass<'_>,
        input: PlacedNode,
        source: PlacedNode,
        temporal: TemporalSample,
    ) -> PlacedNode {
        let mut images = Vec::with_capacity(prepared.named.len() + 2);
        for (binding, node) in [(ImageBinding::SOURCE, source), (ImageBinding::INPUT, input)] {
            if let Some(&read) = prepared.reads.iter().find(|r| r.binding == binding) {
                images.push(BoundImage::new(read, InputImage::Single(node)));
            }
        }
        images.extend_from_slice(&prepared.named);
        let pass = ShaderPass {
            shader: prepared.definition.shader.clone(),
            kind: prepared.definition.kind,
            properties: prepared.definition.properties.clone(),
            temporal,
        };
        self.intern_node(RenderNodeKind::Pass { images, pass }, prepared.bounds)
    }
}

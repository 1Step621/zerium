//! Resolve layer-relative capture and visibility rules before building GPU dependencies.
use std::{collections::HashMap, sync::Arc};

use zerium_core::{
    plugin::TextureInput,
    project::{
        EffectInstanceId, ItemId, LayerId, RenderPlacement, RenderResultSettings, SampledProperties,
    },
};

use crate::engine::processing::visual::scene::TextureInputId;

pub(crate) struct CaptureDefinition {
    input: TextureInputId,
    source_layer: LayerId,
    range: RenderResultSettings,
}

impl CaptureDefinition {
    pub(crate) fn resolve(
        item: ItemId,
        effect: Option<EffectInstanceId>,
        source_layer: LayerId,
        input: &TextureInput,
        properties: &SampledProperties,
    ) -> Option<Self> {
        let TextureInput::RenderResult {
            id,
            start_offset,
            end_offset,
            hide_original,
            ..
        } = input
        else {
            return None;
        };
        let range = RenderResultSettings::read(start_offset, end_offset, hide_original, |id| {
            properties.get(id)
        })
        .expect("render_result properties come from validated schemas");
        Some(Self {
            input: TextureInputId {
                item_id: item,
                effect_id: effect,
                input_id: id.clone(),
            },
            source_layer,
            range,
        })
    }
}

/// A scene's normal output and each capture are independent consumers of the
/// same nodes. Hiding an original never removes it from the dependency graph.
pub(crate) struct SceneCompositionPlan {
    normal_nodes: Vec<Arc<RenderPlacement>>,
    captures: HashMap<TextureInputId, Vec<Arc<RenderPlacement>>>,
}

impl SceneCompositionPlan {
    pub(crate) fn new(
        nodes: Vec<Arc<RenderPlacement>>,
        definitions: Vec<CaptureDefinition>,
    ) -> Self {
        let normal_nodes = nodes
            .iter()
            .filter(|node| {
                !definitions.iter().any(|capture| {
                    capture.range.hide_original
                        && capture
                            .range
                            .includes(capture.source_layer, node.local_layer())
                })
            })
            .cloned()
            .collect();

        let captures = definitions
            .iter()
            .map(|capture| {
                let captured = nodes
                    .iter()
                    .filter(|node| {
                        capture
                            .range
                            .includes(capture.source_layer, node.local_layer())
                            && !definitions.iter().any(|nested| {
                                nested.source_layer != node.local_layer()
                                    && capture
                                        .range
                                        .includes(capture.source_layer, nested.source_layer)
                                    && nested.range.hide_original
                                    && nested
                                        .range
                                        .includes(nested.source_layer, node.local_layer())
                            })
                    })
                    .cloned()
                    .collect();
                (capture.input.clone(), captured)
            })
            .collect();
        Self {
            normal_nodes,
            captures,
        }
    }

    pub(crate) fn normal_nodes(&self) -> &[Arc<RenderPlacement>] {
        &self.normal_nodes
    }

    pub(crate) fn captured_nodes(&self, input: &TextureInputId) -> &[Arc<RenderPlacement>] {
        &self.captures[input]
    }
}

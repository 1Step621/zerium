//! Resolve property contracts for items, effects, and scene instances.
use crate::{
    project::{EffectInstanceId, TimelineItem, TimelineItemKind, model::SceneDefinitions},
    property::PropertySchema,
};

/// Declarations in inspector order. Scene instances expose only their arguments.
pub(crate) fn property_schemas<'a>(
    scenes: &'a SceneDefinitions,
    item: &'a TimelineItem,
    effect: Option<EffectInstanceId>,
) -> Vec<&'a PropertySchema> {
    if let Some(id) = effect {
        return item
            .effect(id)
            .map(|effect| effect.schema().properties().iter().collect())
            .unwrap_or_default();
    }
    match item.kind() {
        TimelineItemKind::Plugin { schema, .. } => schema.properties().iter().collect(),
        TimelineItemKind::Scene { scene_id } => scenes
            .get(scene_id)
            .map(|scene| scene.argument_schemas())
            .unwrap_or_default(),
    }
}

pub(crate) fn resolve_property_schema<'a>(
    scenes: &'a SceneDefinitions,
    item: &'a TimelineItem,
    effect: Option<EffectInstanceId>,
    id: &str,
) -> Option<&'a PropertySchema> {
    if let Some(effect) = effect {
        return item.effect(effect)?.schema().property(id);
    }
    match item.kind() {
        TimelineItemKind::Plugin { schema, .. } => schema.property(id),
        TimelineItemKind::Scene { scene_id } => {
            Some(scenes.get(scene_id)?.argument(id)?.input_schema())
        }
    }
}

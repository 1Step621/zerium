//! Consumer-independent scene placement, clipping and traversal.
use std::ops::Range;

use uuid::Uuid;

use crate::{
    project::{
        ItemId, SceneDefinition, TimelineItem,
        evaluation::scene::{properties::SceneBindings, runtime_item_id, scene_runtime_namespace},
        model::{SceneDefinitions, scene::AnimationExtension},
    },
    time::{Frame, Time},
};

#[derive(Clone, Copy)]
pub(in crate::project::evaluation) enum WalkMode {
    AudioPlan,
    Occupied,
    Definitions { include_hidden: bool },
}

pub(in crate::project::evaluation) struct PlacedItem {
    pub(in crate::project::evaluation) source: TimelineItem,
    pub(in crate::project::evaluation) clip: Range<Frame>,
    pub(in crate::project::evaluation) offset: Frame,
    namespace: Option<Uuid>,
    pub(in crate::project::evaluation) extension: Option<AnimationExtension>,
}

impl PlacedItem {
    pub(in crate::project::evaluation) fn runtime_id(&self) -> ItemId {
        runtime_item_id(self.namespace, self.source.id())
    }
}

pub(in crate::project::evaluation) fn walk_scene<T>(
    scenes: &SceneDefinitions,
    scene: &SceneDefinition,
    mode: WalkMode,
    bindings: &SceneBindings<'_>,
    mut visit: impl FnMut(PlacedItem, &SceneBindings<'_>, Vec<T>) -> Option<T>,
) -> Vec<T> {
    walk_scope(scenes, scene, mode, bindings, None, &mut visit)
}

fn walk_scope<T>(
    scenes: &SceneDefinitions,
    scene: &SceneDefinition,
    mode: WalkMode,
    bindings: &SceneBindings<'_>,
    parent: Option<&PlacedItem>,
    visit: &mut impl FnMut(PlacedItem, &SceneBindings<'_>, Vec<T>) -> Option<T>,
) -> Vec<T> {
    let frame_rate = scene.document().frame_rate();
    let include_hidden = matches!(
        mode,
        WalkMode::Definitions {
            include_hidden: true
        }
    );
    // Definitions own complete item ranges. An instance's placement and
    // stretch must never hide a file reference in a scene definition.
    let parent = parent.filter(|_| !matches!(mode, WalkMode::Definitions { .. }));
    let offset = parent.map_or(Frame::ZERO, |parent| parent.clip.start);
    let stretch = parent.map(|parent| scene.stretch(&parent.source));
    let namespace = parent.map(|parent| scene_runtime_namespace(parent.runtime_id(), scene.id()));
    let mut output = Vec::new();
    for (_, mut source) in scene.document().source_items() {
        let extension = stretch
            .as_ref()
            .and_then(|stretch| stretch.apply(&mut source));
        if !include_hidden {
            if !scene.document().is_item_visible(source.id()) {
                continue;
            }
            source.retain_visible_effects();
        }
        let start = offset.saturating_add(source.start());
        let end = start.saturating_add(source.duration());
        let end = parent.map_or(end, |parent| end.min(parent.clip.end));
        if end <= start {
            continue;
        }
        let item = PlacedItem {
            source,
            clip: start..end,
            offset,
            namespace,
            extension,
        };
        let children = if let Some(scene_id) = item.source.scene_id() {
            let Some(scene) = scenes.get(&scene_id) else {
                continue;
            };
            let time = matches!(mode, WalkMode::AudioPlan)
                .then(|| Time::from_frame(item.source.start(), frame_rate));
            let child_bindings =
                SceneBindings::for_instance(scene, &item.source, time, item.extension, bindings);
            walk_scope(scenes, scene, mode, &child_bindings, Some(&item), visit)
        } else {
            Vec::new()
        };
        if let Some(result) = visit(item, bindings, children) {
            output.push(result);
        }
    }
    output
}

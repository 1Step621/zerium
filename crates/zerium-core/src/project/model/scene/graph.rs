//! Invariants of the scene reference graph, shared by loading and editing.
use std::collections::HashSet;

use crate::project::{SceneId, SceneValidationError, TimelineItem, model::SceneDefinitions};

pub(crate) fn scene_reaches(scenes: &SceneDefinitions, from: SceneId, target: SceneId) -> bool {
    let mut pending = vec![from];
    let mut visited = HashSet::new();
    while let Some(id) = pending.pop() {
        if id == target {
            return true;
        }
        if visited.insert(id)
            && let Some(scene) = scenes.get(&id)
        {
            pending.extend(scene.items().into_iter().filter_map(TimelineItem::scene_id));
        }
    }
    false
}

pub(crate) fn validate_scenes(
    root_scene: SceneId,
    scenes: &SceneDefinitions,
) -> Result<(), SceneValidationError> {
    let mut names = HashSet::new();
    for scene in scenes.values() {
        if !names.insert(scene.name.as_str()) {
            return Err(SceneValidationError::DuplicateSceneName {
                name: scene.name.clone(),
            });
        }
        scene
            .validate_calculations()
            .map_err(|source| SceneValidationError::InScene {
                name: scene.name.clone(),
                source: Box::new(source),
            })?;
        scene
            .validate_bindings(scenes)
            .map_err(|source| SceneValidationError::InScene {
                name: scene.name.clone(),
                source: Box::new(source),
            })?;
    }

    for item in scenes.values().flat_map(|scene| scene.items()) {
        if item.scene_id() == Some(root_scene) {
            return Err(SceneValidationError::RootSceneInstance);
        }
        if let Some(scene_id) = item.scene_id()
            && !scenes.contains_key(&scene_id)
        {
            return Err(SceneValidationError::MissingScene { scene_id });
        }
    }

    fn visit(
        scene_id: SceneId,
        scenes: &SceneDefinitions,
        visiting: &mut HashSet<SceneId>,
        visited: &mut HashSet<SceneId>,
    ) -> Result<(), SceneValidationError> {
        if visited.contains(&scene_id) {
            return Ok(());
        }
        if !visiting.insert(scene_id) {
            return Err(SceneValidationError::SceneCycle);
        }
        let scene = scenes
            .get(&scene_id)
            .ok_or(SceneValidationError::MissingScene { scene_id })?;
        for nested in scene.items().into_iter().filter_map(TimelineItem::scene_id) {
            visit(nested, scenes, visiting, visited)?;
        }
        visiting.remove(&scene_id);
        visited.insert(scene_id);
        Ok(())
    }

    let mut visiting = HashSet::new();
    let mut visited = HashSet::new();
    for scene_id in scenes.keys().copied() {
        visit(scene_id, scenes, &mut visiting, &mut visited)?;
    }
    Ok(())
}

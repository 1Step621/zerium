//! Add independent copies of a checked scene bundle in one undoable edit.
use std::collections::{HashMap, HashSet};

use crate::project::{
    SceneDefinition, SceneId, TimelineDocument, TimelineEditError, TimelineEditor,
    editing::{commands::scene::unique_scene_name, history::EditImpact},
};

impl TimelineEditor {
    pub(crate) fn import_scenes(
        &mut self,
        root: SceneId,
        mut scenes: Vec<SceneDefinition>,
    ) -> Result<SceneId, TimelineEditError> {
        // Allocate duplicate-name suffixes in a stable order.
        scenes.sort_by(|a, b| (a.name(), a.id()).cmp(&(b.name(), b.id())));
        self.try_edit_project(EditImpact::Values, None, |editor| {
            let mut scene_ids = HashMap::new();
            for scene in &scenes {
                scene_ids.insert(scene.id(), SceneId::new());
            }
            let root = *scene_ids
                .get(&root)
                .ok_or(TimelineEditError::SceneNotFound(root))?;
            let mut names = editor
                .project
                .scene_definitions()
                .values()
                .map(|scene| scene.name().to_owned())
                .collect::<HashSet<_>>();
            for source in scenes {
                let source = source
                    .retimed(editor.frame_rate())
                    .map_err(TimelineEditError::InvalidTiming)?;
                let mut items = source.document().source_items();
                for (_, item) in &mut items {
                    item.renew_ids();
                    item.remap_scene(&scene_ids)?;
                }
                let variables = source.variables().to_vec();
                let name = unique_scene_name(source.name(), |name| names.contains(name));
                names.insert(name.clone());
                let mut scene = SceneDefinition::from_project(
                    scene_ids[&source.id()],
                    name,
                    variables,
                    TimelineDocument::from_items(
                        editor.frame_rate(),
                        items,
                        source.hidden_layer_ids().iter().copied(),
                    ),
                );
                scene.set_stretch_point(source.stretch_point());
                editor.project_mut().insert_scene(scene);
            }
            Ok(root)
        })
    }
}

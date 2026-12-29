//! Commands on scene definitions and placed instances.
mod calculation;
mod import;
mod variable;

use std::collections::HashSet;

use crate::{
    project::{
        ItemId, LayerId, SceneDefinition, SceneId, SceneVariable, TimelineDocument, TimelineEditor,
        TimelineItem,
        editing::history::{EditImpact, HistoryKey},
        model::{document::ItemChange, properties::PropertyValues, scene_reaches},
    },
    time::Frame,
};

impl TimelineEditor {
    pub fn set_scene_stretch_point(&mut self, scene_id: SceneId, point: Frame) -> bool {
        if self.active_scene_id() != scene_id || scene_id == self.main_scene_id() {
            return false;
        }
        self.edit_project_if_changed(
            EditImpact::Values,
            Some(HistoryKey::SceneStretchPoint),
            |editor| editor.active_scene_mut().set_stretch_point(point),
        )
    }

    pub fn can_add_scene_instance(&self, scene_id: SceneId) -> bool {
        scene_id != self.main_scene_id()
            && self.scene(scene_id).is_some()
            && !scene_reaches(
                self.project.scene_definitions(),
                scene_id,
                self.active_scene_id(),
            )
    }

    pub fn group_items_as_scene(&mut self, ids: &[ItemId], base_name: &str) -> Option<SceneId> {
        let selected = ids.iter().copied().collect::<HashSet<_>>();
        if selected.is_empty() || selected.iter().any(|id| self.item(*id).is_none()) {
            return None;
        }
        let (start, end, min_layer, target_layer) = {
            let document = self.active_document();
            let mut selected_items = selected
                .iter()
                .filter_map(|id| Some((document.item_layer(*id)?, document.item(*id)?)));
            let (first_layer, first) = selected_items.next()?;
            let mut start = first.start();
            let mut end = first.end_exclusive();
            let mut min_layer = first_layer;
            let mut target_layer = first_layer;
            for (layer, item) in selected_items {
                start = start.min(item.start());
                end = end.max(item.end_exclusive());
                min_layer = LayerId::new(min_layer.get().min(layer.get()));
                target_layer = LayerId::new(target_layer.get().max(layer.get()));
            }
            let collides =
                document.overlaps_on_layer_excluding(target_layer, start, end, &selected);
            if collides {
                return None;
            }
            (start, end, min_layer, target_layer)
        };

        self.edit_project_option(EditImpact::Values, None, |editor| {
            let frame_rate = editor.frame_rate();
            let mut items = selected
                .iter()
                .filter_map(|id| {
                    let layer = editor.active_document().item_layer(*id)?;
                    let item = editor.active_document().item(*id)?.clone();
                    Some((layer, item))
                })
                .collect::<Vec<_>>();
            let variables = editor.variables_for_group(&items);
            let changes = selected.iter().map(|id| ItemChange::Remove(*id));
            editor.apply_item_changes(changes).ok()?;
            for (layer, item) in &mut items {
                *layer = LayerId::new(layer.get().saturating_sub(min_layer.get()));
                item.move_to((item.start() - start).max(Frame::ZERO));
            }
            let scene_id = SceneId::new();
            let names = editor
                .project
                .scene_definitions()
                .values()
                .map(SceneDefinition::name)
                .collect::<HashSet<_>>();
            let name = unique_scene_name(base_name, |candidate| names.contains(candidate));
            let document = TimelineDocument::from_items(frame_rate, items, []);
            let duration = end - start;
            debug_assert_eq!(document.end_frame_exclusive().max(Frame::ONE), duration);
            let instance = ItemId::new();
            let scene = SceneDefinition::from_project(scene_id, name, variables, document);
            let properties = PropertyValues::forwarded_arguments(&scene.argument_schemas())?;
            let instance_item =
                TimelineItem::scene_instance(instance, start, duration, scene_id, properties);
            editor
                .apply_item_changes([ItemChange::Insert {
                    item: instance_item,
                    layer: target_layer,
                }])
                .ok()?;

            editor.project_mut().insert_scene(scene);
            editor.select(instance);
            Some(scene_id)
        })
    }

    pub fn rename_scene(&mut self, scene_id: SceneId, name: impl Into<String>) -> bool {
        let name = name.into();
        let name = name.trim();
        if name.is_empty()
            || self
                .project
                .scene_definitions()
                .values()
                .any(|scene| scene.id() != scene_id && scene.name() == name)
        {
            return false;
        }
        let key = HistoryKey::SceneName(scene_id);
        self.edit_project_if_changed(EditImpact::Metadata, Some(key), |editor| {
            editor
                .project_mut()
                .scene_mut(scene_id)
                .is_some_and(|scene| scene.rename(name))
        })
    }

    pub fn delete_scene(&mut self, scene_id: SceneId) -> bool {
        self.edit_project_if_changed(EditImpact::Values, None, |editor| {
            if !editor.project_mut().delete_scene(scene_id) {
                return false;
            }
            if let Some(path_index) = editor.scene_path.iter().position(|id| *id == scene_id) {
                editor.scene_path.truncate(path_index);
                editor.reset_scene_session();
            }
            editor.selection.clear();
            true
        })
    }

    /// Carry the variables used by the grouped items and their dependencies.
    fn variables_for_group(&self, items: &[(LayerId, TimelineItem)]) -> Vec<SceneVariable> {
        let mut required = HashSet::new();
        for (_, item) in items {
            for (_, id) in item.bindings() {
                required.insert(id.to_owned());
            }
        }
        let mut pending = required.iter().cloned().collect::<Vec<_>>();
        while let Some(id) = pending.pop() {
            if let Some(calculation) = self
                .active_scene()
                .variable(&id)
                .and_then(|variable| variable.calculation())
            {
                for input in &calculation.inputs {
                    if required.insert(input.variable_id.clone()) {
                        pending.push(input.variable_id.clone());
                    }
                }
            }
        }
        self.active_scene()
            .variables()
            .iter()
            .filter(|variable| required.contains(variable.id()))
            .cloned()
            .collect()
    }
}

fn unique_scene_name(base: &str, taken: impl Fn(&str) -> bool) -> String {
    std::iter::once(base.to_owned())
        .chain((2_u64..).map(|index| format!("{base} {index}")))
        .find(|name| !taken(name))
        .expect("a scene name suffix must eventually be available")
}

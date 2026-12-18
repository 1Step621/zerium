//! Scene records and their reconstruction, shared by project and scene files.
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

use serde::{Deserialize, Serialize};

use crate::{
    plugin::PluginRegistry,
    project::{
        LayerId, SceneDefinition, SceneId, SceneVariable, TimelineDocument,
        model::SceneDefinitions,
        persistence::{
            ProjectError,
            items::{ProjectItem, capture_items, load_items},
            make_relative, resolve_path,
        },
        validate_scenes,
    },
    property::PropertySchema,
    time::{Frame, FrameRate},
};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StoredScene {
    pub(crate) id: SceneId,
    pub(crate) name: String,
    pub(crate) stretch_point: Frame,
    pub(crate) variables: Vec<SceneVariable>,
    pub(crate) items: Vec<ProjectItem>,
    pub(crate) hidden_layers: Vec<u64>,
}

impl StoredScene {
    pub(crate) fn capture(scene: &SceneDefinition, project_path: &Path) -> Self {
        Self {
            id: scene.id(),
            name: scene.name().to_owned(),
            stretch_point: scene.stretch_point(),
            variables: scene
                .variables()
                .iter()
                .cloned()
                .map(|mut variable| {
                    if let Some(argument) = variable.as_argument_mut() {
                        argument.map_default_file(|path| make_relative(path, project_path));
                    }
                    variable
                })
                .collect(),
            items: capture_items(scene.document().items_with_layers(), project_path),
            hidden_layers: {
                let mut layers = scene
                    .hidden_layer_ids()
                    .iter()
                    .copied()
                    .map(LayerId::get)
                    .collect::<Vec<_>>();
                layers.sort_unstable();
                layers
            },
        }
    }

    /// Resolve file defaults and prepare argument contracts before loading any instances.
    fn prepare_variables(
        &mut self,
        project_path: &Path,
    ) -> Result<Vec<PropertySchema>, ProjectError> {
        if self.name.trim().is_empty() {
            return Err(ProjectError::InvalidData(
                "Scene name cannot be empty".into(),
            ));
        }
        let mut ids = HashSet::new();
        let mut schemas = Vec::with_capacity(self.variables.len());
        for variable in &mut self.variables {
            if !ids.insert(variable.id().to_owned()) {
                return Err(ProjectError::InvalidData(
                    "Duplicate scene variable ID".into(),
                ));
            }
            if let Some(argument) = variable.as_argument_mut() {
                argument.map_default_file(|path| resolve_path(path, project_path));
                let schema = argument.input_schema();
                schema.validate().map_err(|error| ProjectError::Property {
                    owner: format!("Scene '{}'", self.name),
                    source: error,
                })?;
                schemas.push(schema.clone());
            }
        }
        Ok(schemas)
    }
}

pub(crate) fn load_scenes(
    mut definitions: Vec<StoredScene>,
    frame_rate: FrameRate,
    root_scene: SceneId,
    path: &Path,
    plugins: &PluginRegistry,
) -> Result<SceneDefinitions, ProjectError> {
    let mut scene_ids = HashSet::new();
    let mut scene_schemas = HashMap::new();
    for scene in &mut definitions {
        if scene.id.get().is_nil() || !scene_ids.insert(scene.id) {
            return Err(ProjectError::InvalidData(format!(
                "Scene ID {} is invalid or duplicated",
                scene.id
            )));
        }
        scene_schemas.insert(scene.id, scene.prepare_variables(path)?);
    }

    let mut item_ids = HashSet::new();
    let mut effect_ids = HashSet::new();
    let mut scenes = SceneDefinitions::new();
    for scene in definitions {
        let scene_id = scene.id;
        let scene_items = load_items(
            scene.items,
            path,
            &scene_schemas,
            &mut item_ids,
            &mut effect_ids,
            plugins,
            frame_rate,
        )?;
        let variables = scene.variables;
        let mut definition = SceneDefinition::from_project(
            scene_id,
            scene.name,
            variables,
            TimelineDocument::from_items(
                frame_rate,
                scene_items,
                scene.hidden_layers.into_iter().map(LayerId::new),
            ),
        );
        if scene.stretch_point < Frame::ZERO || scene.stretch_point >= definition.duration() {
            return Err(ProjectError::InvalidData(
                "Scene stretch point is outside its duration".into(),
            ));
        }
        definition.set_stretch_point(scene.stretch_point);
        scenes.insert(scene_id, definition);
    }
    if !scenes.contains_key(&root_scene) {
        return Err(ProjectError::InvalidData("Root scene was not found".into()));
    }
    validate_scenes(root_scene, &scenes).map_err(ProjectError::Scene)?;
    Ok(scenes)
}

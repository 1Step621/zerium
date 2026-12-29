//! Portable scene files with their nested scene definitions.

use std::{collections::HashSet, path::Path};

use serde::{Deserialize, Serialize};

use crate::{
    plugin::PluginRegistry,
    project::{
        SceneDefinition, SceneId, TimelineEditError, TimelineEditor, TimelineItem,
        TimelineSnapshot,
        persistence::{
            CurrentJson, DocumentKind, FORMAT_VERSION, ProjectError, invalid_format, migration,
            scene_definitions::{StoredScene, load_scenes},
        },
    },
    time::FrameRate,
};

/// Suggested filename suffix; the OS extension is still `.zero`.
pub const SCENE_FILE_SUFFIX: &str = ".scene.zero";

pub struct LoadedScene {
    root: SceneId,
    scenes: Vec<SceneDefinition>,
}

impl LoadedScene {
    pub fn import(self, editor: &mut TimelineEditor) -> Result<SceneId, TimelineEditError> {
        editor.import_scenes(self.root, self.scenes)
    }
}

pub fn encode_scene(
    snapshot: &TimelineSnapshot,
    root: SceneId,
    path: &Path,
) -> Result<String, ProjectError> {
    let mut pending = vec![root];
    let mut visited = HashSet::new();
    let mut scenes = Vec::new();
    while let Some(id) = pending.pop() {
        if !visited.insert(id) {
            continue;
        }
        let scene = snapshot
            .scene(id)
            .ok_or_else(|| ProjectError::InvalidData("Referenced scene was not found".into()))?;
        pending.extend(scene.items().into_iter().filter_map(TimelineItem::scene_id));
        scenes.push(StoredScene::capture(scene, path));
    }
    scenes.sort_by(|a, b| (a.id != root, &a.name, a.id).cmp(&(b.id != root, &b.name, b.id)));
    let file = SceneFile {
        kind: DocumentKind::Scene,
        format_version: FORMAT_VERSION,
        frame_rate: [
            snapshot.frame_rate().numerator(),
            snapshot.frame_rate().denominator(),
        ],
        root_scene: root,
        scenes,
    };
    serde_json::to_string_pretty(&file).map_err(|error| ProjectError::Encode {
        message: format!("Failed to serialize scene: {error}"),
        source: error,
    })
}

pub fn decode_scene(
    source: &str,
    path: &Path,
    plugins: &PluginRegistry,
) -> Result<LoadedScene, ProjectError> {
    let (_, current) = migration::document(source, plugins)?;
    load_current(current, path, plugins)
}

pub(super) fn load_current(
    current: CurrentJson<'_>,
    path: &Path,
    plugins: &PluginRegistry,
) -> Result<LoadedScene, ProjectError> {
    let file: SceneFile = current.deserialize().map_err(invalid_format)?;
    if file.kind != DocumentKind::Scene {
        return Err(ProjectError::InvalidData(
            "The selected file is not a scene file".into(),
        ));
    }
    let frame_rate = FrameRate::new(file.frame_rate[0], file.frame_rate[1])
        .ok_or_else(|| ProjectError::InvalidData("Invalid scene frame rate".into()))?;
    let root = file.root_scene;
    let scenes = load_scenes(
        &mut Default::default(),
        file.scenes,
        frame_rate,
        root,
        path,
        plugins,
    )?;
    Ok(LoadedScene {
        root,
        scenes: scenes.into_values().collect(),
    })
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SceneFile {
    #[serde(rename = "type")]
    kind: DocumentKind,
    format_version: u32,
    frame_rate: [u32; 2],
    root_scene: SceneId,
    scenes: Vec<StoredScene>,
}

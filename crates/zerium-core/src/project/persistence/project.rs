//! Project file representation, capture, and checked reconstruction.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::{
    plugin::PluginRegistry,
    project::{
        BeatGuide, Pocket, PocketId, ProjectId, ProjectResolution, SceneId, TimelineEditor,
        TimelineProject, TimelineSnapshot,
        persistence::{
            CurrentJson, FORMAT_VERSION, ProjectError, invalid_format,
            items::{ItemLoader, ProjectItem},
            migration,
            scene_definitions::{StoredScene, load_scenes},
        },
    },
    time::{Frame, FrameRate},
};

pub const PROJECT_EXTENSION: &str = "zero";

#[derive(Clone)]
pub struct LoadedProject {
    project: TimelineProject,
    playhead: Frame,
}

impl LoadedProject {
    pub fn apply(self, editor: &mut TimelineEditor) {
        editor.replace_project(self.project, self.playhead);
    }
}

pub fn encode(snapshot: &TimelineSnapshot, project_path: &Path) -> Result<String, ProjectError> {
    let file = ProjectFile::capture(snapshot, project_path);
    serde_json::to_string_pretty(&file).map_err(|error| ProjectError::Encode {
        message: format!("Failed to serialize project: {error}"),
        source: error,
    })
}

pub fn decode(
    source: &str,
    project_path: &Path,
    plugins: &PluginRegistry,
) -> Result<LoadedProject, ProjectError> {
    let (_, current) = migration::document(source, plugins)?;
    load_current(current, project_path, plugins)
}

pub(super) fn load_current(
    current: CurrentJson<'_>,
    project_path: &Path,
    plugins: &PluginRegistry,
) -> Result<LoadedProject, ProjectError> {
    let file: ProjectFile = current.deserialize().map_err(invalid_format)?;
    file.into_loaded(project_path, plugins)
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ProjectFile {
    format_version: u32,
    project_id: ProjectId,
    resolution: [u32; 2],
    frame_rate: [u32; 2],
    beat_guide: BeatGuide,
    export_settings: crate::project::ExportSettings,
    playhead: Frame,
    main_scene: SceneId,
    scenes: Vec<StoredScene>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pockets: Vec<StoredPocket>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct StoredPocket {
    id: PocketId,
    items: Vec<ProjectItem>,
}

impl ProjectFile {
    fn capture(snapshot: &TimelineSnapshot, project_path: &Path) -> Self {
        let scenes = snapshot
            .scenes()
            .into_iter()
            .map(|scene| StoredScene::capture(scene, project_path))
            .collect();
        Self {
            format_version: FORMAT_VERSION,
            project_id: snapshot.project_id(),
            resolution: [
                snapshot.resolution().width(),
                snapshot.resolution().height(),
            ],
            frame_rate: [
                snapshot.frame_rate().numerator(),
                snapshot.frame_rate().denominator(),
            ],
            beat_guide: snapshot.beat_guide(),
            export_settings: {
                let mut settings = snapshot.export_settings().clone();
                settings.destination = settings
                    .destination
                    .map(|path| crate::project::persistence::make_relative(&path, project_path));
                settings
            },
            playhead: snapshot.playhead(),
            main_scene: snapshot.main_scene_id(),
            scenes,
            pockets: snapshot
                .pockets()
                .iter()
                .map(|pocket| StoredPocket {
                    id: pocket.id(),
                    items: pocket
                        .items()
                        .map(|item| ProjectItem::capture(item, None, project_path))
                        .collect(),
                })
                .collect(),
        }
    }

    fn into_loaded(
        self,
        path: &Path,
        plugins: &PluginRegistry,
    ) -> Result<LoadedProject, ProjectError> {
        let project_id = self.project_id;
        if project_id.get().is_nil() {
            return Err(ProjectError::InvalidData("Invalid project ID".into()));
        }
        let frame_rate = FrameRate::new(self.frame_rate[0], self.frame_rate[1])
            .ok_or_else(|| ProjectError::InvalidData("Invalid frame rate".into()))?;
        let resolution = ProjectResolution::new(self.resolution[0], self.resolution[1])
            .ok_or_else(|| ProjectError::InvalidData("Invalid resolution".into()))?;
        let main_scene = self.main_scene;
        let mut loader = ItemLoader::default();
        let scenes = load_scenes(
            &mut loader,
            self.scenes,
            frame_rate,
            main_scene,
            path,
            plugins,
        )?;
        if self.playhead < Frame::ZERO || self.playhead > Frame::MAX_POSITION {
            return Err(ProjectError::InvalidData("Invalid playhead frame".into()));
        }
        let mut export_settings = self.export_settings;
        export_settings
            .validate()
            .map_err(ProjectError::ExportSettings)?;
        export_settings.destination = export_settings
            .destination
            .map(|destination| crate::project::persistence::resolve_path(&destination, path));
        let mut project = TimelineProject::new(
            project_id,
            main_scene,
            scenes,
            resolution,
            self.beat_guide,
            export_settings,
        );
        let mut ids = std::collections::HashSet::new();
        for pocket in self.pockets {
            if pocket.id.get().is_nil() || !ids.insert(pocket.id) || pocket.items.is_empty() {
                return Err(ProjectError::InvalidData("Invalid or empty pocket".into()));
            }
            let mut items = Vec::with_capacity(pocket.items.len());
            for record in pocket.items {
                if record.layer.is_some() {
                    return Err(ProjectError::InvalidData(
                        "Pocket item cannot have a layer".into(),
                    ));
                }
                let item = loader.load_item(record, path, plugins, frame_rate)?;
                if item.scene_id() == Some(main_scene) {
                    return Err(ProjectError::InvalidData(
                        "Pocket cannot contain the main scene".into(),
                    ));
                }
                items.push(std::sync::Arc::new(item));
            }
            project.pockets_mut().push(Pocket {
                id: pocket.id,
                items,
            });
        }
        Ok(LoadedProject {
            project,
            playhead: self.playhead,
        })
    }
}

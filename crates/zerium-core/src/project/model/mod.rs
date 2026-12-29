//! Authored project state and the invariants of its domain objects.
pub mod animation;
pub(crate) mod document;
mod identity;
mod pocket;
pub use pocket::{Pocket, PocketTarget};
pub(crate) mod item;
pub(crate) mod properties;
pub(crate) mod scene;
mod settings;
use std::{collections::HashMap, sync::Arc};

pub use identity::{EffectInstanceId, ItemId, LayerId, PocketId, ProjectId, SceneId};
pub(crate) use scene::{scene_reaches, validate_scenes};
pub(crate) use settings::retime_frame;
pub use settings::{
    AudioCodec, BeatGuide, ExportBitDepth, ExportColorRange, ExportColorSettings, ExportColorSpace,
    ExportContainer, ExportSettings, ExportSettingsError, ProjectResolution, ProjectSettingsError,
    VideoCodec,
};

use crate::{
    project::{SceneDefinition, TimelineDocument},
    time::FrameRate,
};

pub(super) type SceneDefinitions = HashMap<SceneId, SceneDefinition>;

/// Persistent state for one timeline project. Mutations are coordinated by
/// `TimelineEditor`, which also exposes immutable snapshots to background work.
#[derive(Clone)]
pub(crate) struct TimelineProject {
    id: ProjectId,
    main_scene: SceneId,
    scenes: Arc<SceneDefinitions>,
    pub(super) pockets: Arc<Vec<Pocket>>,
    resolution: ProjectResolution,
    beat_guide: BeatGuide,
    export_settings: ExportSettings,
}

impl TimelineProject {
    /// A new project starts with one empty main scene and default authored settings.
    pub(crate) fn empty(frame_rate: FrameRate, resolution: ProjectResolution) -> Self {
        let id = ProjectId::new();
        let main_scene = SceneId::new();
        let scene = SceneDefinition::from_project(
            main_scene,
            "Main".to_owned(),
            Vec::new(),
            TimelineDocument::new(frame_rate),
        );
        Self::new(
            id,
            main_scene,
            SceneDefinitions::from([(main_scene, scene)]),
            resolution,
            BeatGuide::default(),
            ExportSettings::default(),
        )
    }

    pub(crate) fn new(
        id: ProjectId,
        main_scene: SceneId,
        scenes: SceneDefinitions,
        resolution: ProjectResolution,
        beat_guide: BeatGuide,
        export_settings: ExportSettings,
    ) -> Self {
        Self {
            id,
            main_scene,
            scenes: Arc::new(scenes),
            pockets: Arc::default(),
            resolution,
            beat_guide,
            export_settings,
        }
    }

    /// Every definition owns its local clock, including its stretch anchor.
    /// Prepare the entire project before publishing a frame-rate change.
    pub(crate) fn with_settings(
        &self,
        frame_rate: FrameRate,
        resolution: ProjectResolution,
        beat_guide: BeatGuide,
        export_settings: ExportSettings,
    ) -> Result<Self, ProjectSettingsError> {
        export_settings.validate()?;
        let mut project = Self {
            resolution,
            beat_guide,
            export_settings,
            ..self.clone()
        };
        if self.main_scene().document().frame_rate() != frame_rate {
            for pocket in project.pockets_mut() {
                pocket.retime(self.main_scene().document().frame_rate(), frame_rate)?;
            }
            project.scenes = Arc::new(
                self.scenes
                    .iter()
                    .map(|(id, scene)| Ok((*id, scene.retimed(frame_rate)?)))
                    .collect::<Result<_, ProjectSettingsError>>()?,
            );
        }
        Ok(project)
    }

    pub(crate) fn main_scene(&self) -> &SceneDefinition {
        &self.scenes[&self.main_scene]
    }

    pub(crate) fn id(&self) -> ProjectId {
        self.id
    }

    pub(crate) fn main_scene_id(&self) -> SceneId {
        self.main_scene
    }

    pub(crate) fn resolution(&self) -> ProjectResolution {
        self.resolution
    }

    pub(crate) fn beat_guide(&self) -> BeatGuide {
        self.beat_guide
    }

    pub(crate) fn export_settings(&self) -> &ExportSettings {
        &self.export_settings
    }

    /// The main scene first, followed by the remaining scenes by name and ID.
    pub(crate) fn scenes(&self) -> Vec<&SceneDefinition> {
        let mut scenes = self.scenes.values().collect::<Vec<_>>();
        scenes.sort_by(|a, b| {
            (a.id() != self.main_scene_id(), a.name(), a.id()).cmp(&(
                b.id() != self.main_scene_id(),
                b.name(),
                b.id(),
            ))
        });
        scenes
    }

    pub(crate) fn scene(&self, id: SceneId) -> Option<&SceneDefinition> {
        self.scenes.get(&id)
    }

    pub(super) fn scene_definitions(&self) -> &SceneDefinitions {
        &self.scenes
    }

    pub(crate) fn scene_mut(&mut self, id: SceneId) -> Option<&mut SceneDefinition> {
        Arc::make_mut(&mut self.scenes).get_mut(&id)
    }

    pub(crate) fn scenes_mut(&mut self) -> impl Iterator<Item = &mut SceneDefinition> {
        Arc::make_mut(&mut self.scenes).values_mut()
    }

    pub(crate) fn insert_scene(&mut self, scene: SceneDefinition) {
        Arc::make_mut(&mut self.scenes).insert(scene.id(), scene);
    }

    pub(crate) fn pockets_mut(&mut self) -> &mut Vec<Pocket> {
        Arc::make_mut(&mut self.pockets)
    }

    pub(crate) fn delete_scene(&mut self, id: SceneId) -> bool {
        if id == self.main_scene || !self.scenes.contains_key(&id) {
            return false;
        }
        Arc::make_mut(&mut self.scenes).remove(&id);
        self.pockets_mut().retain_mut(|pocket| {
            pocket.items.retain(|entry| entry.scene_id() != Some(id));
            !pocket.items.is_empty()
        });
        for scene in self.scenes_mut() {
            scene.remove_scene_instances(id);
        }
        true
    }
}

//! Consumer projections of evaluated scenes.
mod error;
pub use error::{AudioCalculationDiagnostic, CalculationDiagnostic, CalculationFailure};

mod audio;
mod media;
mod render;
pub(crate) mod scene;
pub use audio::{AudioClipId, AudioTimelineSnapshot, AudioTimelineSource, EvaluatedAudioGain};
pub use render::{
    RenderEvaluation, RenderPlacement, RenderPropertyTarget, ResolvedRenderProperties,
};

use std::sync::Arc;

use crate::{
    media::{MediaMetadataCache, ProbedFile},
    project::{
        BeatGuide, ExportSettings, ProjectId, ProjectResolution, SceneDefinition, SceneId,
        evaluation::scene::variables::SceneEvaluationCache, model::TimelineProject,
    },
    time::{Frame, FrameRate},
};

/// An immutable view rooted at the active scene for preview or Main for save and export.
/// It shares project data and caches with the editor, without its interaction state or history.
#[derive(Clone)]
pub struct TimelineSnapshot {
    project: Arc<TimelineProject>,
    evaluations: Arc<SceneEvaluationCache>,
    media_cache: Arc<MediaMetadataCache>,
    playhead: Frame,
    project_revision: u64,
    scene_id: SceneId,
}

impl TimelineSnapshot {
    pub(crate) fn new(
        project: Arc<TimelineProject>,
        scene_id: SceneId,
        evaluations: Arc<SceneEvaluationCache>,
        media_cache: Arc<MediaMetadataCache>,
        playhead: Frame,
        project_revision: u64,
    ) -> Self {
        debug_assert!(project.scene(scene_id).is_some());
        Self {
            project,
            scene_id,
            evaluations,
            media_cache,
            playhead,
            project_revision,
        }
    }

    fn root_scene(&self) -> &SceneDefinition {
        self.scene(self.scene_id).expect("snapshot scene exists")
    }

    /// Refresh an export snapshot without publishing observations to the live editor.
    pub fn with_media_files(mut self, files: &[ProbedFile]) -> Self {
        if !files.is_empty() {
            Arc::make_mut(&mut self.media_cache).update(files, &[]);
        }
        self
    }

    pub fn project_revision(&self) -> u64 {
        self.project_revision
    }

    pub(crate) fn pockets(&self) -> &[crate::project::Pocket] {
        &self.project.pockets
    }

    pub(crate) fn project_id(&self) -> ProjectId {
        self.project.id()
    }

    pub fn resolution(&self) -> ProjectResolution {
        self.project.resolution()
    }

    pub fn beat_guide(&self) -> BeatGuide {
        self.project.beat_guide()
    }

    pub fn export_settings(&self) -> &ExportSettings {
        self.project.export_settings()
    }

    pub fn main_scene_id(&self) -> SceneId {
        self.project.main_scene_id()
    }

    pub fn scene(&self, id: SceneId) -> Option<&SceneDefinition> {
        self.project.scene(id)
    }

    /// The main scene first, followed by the remaining scenes by name and ID.
    pub fn scenes(&self) -> Vec<&SceneDefinition> {
        self.project.scenes()
    }

    pub fn media_cache(&self) -> &MediaMetadataCache {
        &self.media_cache
    }

    pub fn frame_rate(&self) -> FrameRate {
        self.root_scene().document().frame_rate()
    }

    pub fn playhead(&self) -> Frame {
        self.playhead
    }

    pub fn render_evaluation(&self) -> RenderEvaluation<'_> {
        RenderEvaluation::new(
            &self.evaluations,
            self.root_scene(),
            self.project.scene_definitions(),
        )
    }

    pub fn end_frame_exclusive(&self) -> Frame {
        self.root_scene().document().end_frame_exclusive()
    }
}

pub use scene::{SampledProperties, item::RenderResultSettings, variables::SceneEvaluation};

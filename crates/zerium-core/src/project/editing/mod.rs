//! Timeline editing, session state, and undoable commands.
mod error;
pub use error::TimelineEditError;
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use self::history::{EditHistory, EditImpact};
use crate::{
    media::{MediaDependency, MediaMetadataCache, ProbedFile},
    plugin::PluginRegistry,
    project::{
        PropertyAddress, ScalarAddress, SceneEvaluation, TimelineSnapshot,
        evaluation::scene::{properties::SceneBindings, variables::SceneEvaluationCache},
        model::{
            BeatGuide, EffectInstanceId, ItemId, LayerId, ProjectResolution, ProjectSettingsError,
            SceneId, TimelineProject,
            document::TimelineDocument,
            item::TimelineItem,
            properties::contract::{property_schemas, resolve_property_schema},
            retime_frame,
            scene::SceneDefinition,
        },
    },
    property::{PropertyCoord, PropertySchema, ScalarSchema, ScalarValue},
    time::{Frame, FrameRate, Time},
};

pub(crate) mod commands;
mod gesture;
pub(crate) mod history;
mod session;

pub use self::{
    commands::{
        AnimationStopEdit, AnimationTrackEdit, AnimationValuePlan, CoordinateEdits,
        CoordinateValue, ItemMoveEdit, ItemResizeEdit, ValueEdit, ValueEditTarget,
    },
    gesture::{EditContext, EditSession},
};

/// Read the properties displayed for one item at a fixed time.
pub struct PropertyReader<'a> {
    item: &'a TimelineItem,
    bindings: SceneBindings<'a>,
    time: Time,
}

impl PropertyReader<'_> {
    pub fn array_len(&self, effect: Option<EffectInstanceId>, id: &str) -> Option<usize> {
        self.item.property_values(effect)?.property(id)?.array_len()
    }

    pub fn value(
        &self,
        effect: Option<EffectInstanceId>,
        schema: &PropertySchema,
        coord: PropertyCoord,
    ) -> Option<ScalarValue> {
        let scalar = self.item.property_values(effect)?.get(schema.id(), coord)?;
        Some(self.bindings.evaluate_scalar(
            self.item,
            scalar,
            schema.scalar(coord)?,
            Some(self.time),
            None,
            |_, _| {},
        ))
    }
}

/// A stopped cursor is frame-exact; playback keeps its continuous sample time.
/// The displayed frame is derived so these positions cannot drift apart.
#[derive(Clone, Copy, PartialEq, Eq)]
enum PlayheadPosition {
    Stopped(Frame),
    Playing(Time),
}

impl PlayheadPosition {
    fn frame(self, rate: FrameRate) -> Frame {
        match self {
            Self::Stopped(frame) => frame,
            Self::Playing(time) => time.nearest_frame(rate),
        }
    }

    fn time(self, rate: FrameRate) -> Time {
        match self {
            Self::Stopped(frame) => Time::from_frame(frame, rate),
            Self::Playing(time) => time,
        }
    }
}

/// Coordinates timeline documents, editor session state, history, and commands.
///
/// Persistent item/layer invariants belong to `TimelineDocument`; this type owns
/// cross-document concerns such as scene navigation, revisions, and undo/redo.
pub struct TimelineEditor {
    evaluations: Arc<SceneEvaluationCache>,
    plugins: Arc<PluginRegistry>,
    project: Arc<TimelineProject>,
    media_cache: Arc<MediaMetadataCache>,
    scene_path: Vec<SceneId>,
    position: PlayheadPosition,
    selection: HashSet<ItemId>,
    revisions: Revisions,
    history: EditHistory,
    /// Override individual command keys while applying a gesture update.
    active_gesture: Option<u64>,
}

/// The revisions that tell the editor's consumers what changed.
#[derive(Clone, Copy, Debug, Default)]
struct Revisions {
    /// Monotonic lifetime of the session. Undo never restores it, so an edit
    /// context can tell that it belongs to an older state.
    edit: u64,
    /// The identity of the authored project. Undo restores it, so a saved
    /// project can be told apart from the current one.
    project: u64,
    /// Advances when the rendered image may have changed.
    render: u64,
    /// Identifies the positions of array rows. Undo restores the layout with the project.
    property_layout: u64,
}

impl TimelineEditor {
    fn project_mut(&mut self) -> &mut TimelineProject {
        Arc::make_mut(&mut self.project)
    }

    pub fn new(frame_rate: FrameRate, plugins: Arc<PluginRegistry>) -> Self {
        let project = TimelineProject::empty(frame_rate, ProjectResolution::DEFAULT);
        Self {
            plugins,
            evaluations: Arc::default(),
            project: Arc::new(project),
            media_cache: Arc::default(),
            scene_path: Vec::new(),
            position: PlayheadPosition::Stopped(Frame::ZERO),
            selection: HashSet::new(),
            revisions: Revisions::default(),
            history: EditHistory::default(),
            active_gesture: None,
        }
    }

    fn advance_render_revision(&mut self) {
        self.revisions.render = self.revisions.render.saturating_add(1);
    }

    /// Metadata changes can reuse the current rendered frame.
    fn advance_project_revision(&mut self, impact: EditImpact) {
        self.advance_edit_revision();
        self.revisions.project = self.revisions.edit;
        if impact != EditImpact::Metadata {
            self.advance_render_revision();
        }
    }

    fn advance_edit_revision(&mut self) {
        self.revisions.edit = self
            .revisions
            .edit
            .checked_add(1)
            .expect("edit revision exhausted");
    }

    pub fn property_layout_revision(&self) -> u64 {
        self.revisions.property_layout
    }

    fn advance_property_layout_revision(&mut self) {
        self.revisions.property_layout = self.revisions.edit;
    }

    pub fn project_revision(&self) -> u64 {
        self.revisions.project
    }

    pub fn plugin_registry(&self) -> &Arc<PluginRegistry> {
        &self.plugins
    }

    /// Capture the whole project for persistence and Main-scene export.
    pub fn snapshot(&self) -> TimelineSnapshot {
        self.snapshot_at(self.main_scene_id())
    }

    /// Capture the currently edited scene.
    pub fn preview_snapshot(&self) -> TimelineSnapshot {
        self.snapshot_at(self.active_scene_id())
    }

    fn snapshot_at(&self, scene: SceneId) -> TimelineSnapshot {
        TimelineSnapshot::new(
            self.project.clone(),
            scene,
            self.evaluations.clone(),
            self.media_cache.clone(),
            self.playhead(),
            self.project_revision(),
        )
    }

    /// Capture the currently edited scene for audio.
    pub fn audio_snapshot(&self) -> crate::project::AudioTimelineSnapshot {
        self.preview_snapshot().audio_snapshot()
    }

    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    pub(crate) fn replace_project(&mut self, project: TimelineProject, playhead: Frame) {
        self.project = Arc::new(project);
        self.media_cache = Arc::default();
        self.scene_path.clear();
        self.reset_scene_session();
        self.position = PlayheadPosition::Stopped(playhead);
        self.history.clear();
        // Reopening the same project must invalidate outstanding edit targets.
        self.advance_project_revision(EditImpact::Values);
        self.advance_property_layout_revision();
    }

    pub fn media_cache(&self) -> &MediaMetadataCache {
        &self.media_cache
    }

    /// A scan or import invalidates the preview once, regardless of the number of files.
    pub fn update_media(&mut self, files: &[ProbedFile], invalidated: &[MediaDependency]) -> bool {
        if files.is_empty() && invalidated.is_empty() {
            return false;
        }
        let changed = Arc::make_mut(&mut self.media_cache).update(files, invalidated);
        if changed {
            self.advance_render_revision();
        }
        changed
    }

    pub fn render_revision(&self) -> u64 {
        self.revisions.render
    }

    pub fn frame_rate(&self) -> FrameRate {
        self.project.main_scene().document().frame_rate()
    }

    pub fn resolution(&self) -> ProjectResolution {
        self.project.resolution()
    }

    pub fn beat_guide(&self) -> BeatGuide {
        self.project.beat_guide()
    }

    pub fn export_settings(&self) -> &crate::project::ExportSettings {
        self.project.export_settings()
    }

    pub fn update_export_destination(
        &mut self,
        destination: std::path::PathBuf,
    ) -> Result<bool, ProjectSettingsError> {
        let mut settings = self.export_settings().clone();
        settings.destination = Some(destination);
        self.apply_settings(
            self.resolution(),
            self.frame_rate(),
            self.beat_guide(),
            settings,
            self.position,
        )
    }

    pub fn update_project_settings(
        &mut self,
        resolution: ProjectResolution,
        frame_rate: FrameRate,
        beat_guide: BeatGuide,
        export_settings: crate::project::ExportSettings,
    ) -> Result<bool, ProjectSettingsError> {
        let position = PlayheadPosition::Stopped(retime_frame(
            self.playhead(),
            self.frame_rate(),
            frame_rate,
        )?);
        self.apply_settings(
            resolution,
            frame_rate,
            beat_guide,
            export_settings,
            position,
        )
    }

    fn apply_settings(
        &mut self,
        resolution: ProjectResolution,
        frame_rate: FrameRate,
        beat_guide: BeatGuide,
        export_settings: crate::project::ExportSettings,
        position: PlayheadPosition,
    ) -> Result<bool, ProjectSettingsError> {
        if self.resolution() == resolution
            && self.frame_rate() == frame_rate
            && self.beat_guide() == beat_guide
            && self.export_settings() == &export_settings
        {
            return Ok(false);
        }
        let project =
            self.project
                .with_settings(frame_rate, resolution, beat_guide, export_settings)?;
        Ok(
            self.edit_project_if_changed(EditImpact::Values, None, |editor| {
                editor.project = Arc::new(project);
                editor.position = position;
                true
            }),
        )
    }

    fn active_document(&self) -> &TimelineDocument {
        self.active_scene().document()
    }

    /// The mutating surface of the active scene's document.
    fn active_document_mut(&mut self) -> &mut TimelineDocument {
        self.active_scene_mut().document_mut()
    }

    pub fn main_scene_id(&self) -> SceneId {
        self.project.main_scene_id()
    }

    pub fn active_scene_id(&self) -> SceneId {
        self.scene_path
            .last()
            .copied()
            .unwrap_or(self.main_scene_id())
    }

    pub fn evaluate_default_variables(&self) -> Arc<SceneEvaluation> {
        self.evaluations.default_variables(self.active_scene())
    }

    pub fn active_scene(&self) -> &SceneDefinition {
        self.scene(self.active_scene_id())
            .expect("active scene exists")
    }

    fn active_scene_mut(&mut self) -> &mut SceneDefinition {
        let id = self.active_scene_id();
        self.project_mut()
            .scene_mut(id)
            .expect("active scene exists")
    }

    /// The main scene first, followed by the remaining scenes by name and ID.
    pub fn scenes(&self) -> Vec<&SceneDefinition> {
        self.project.scenes()
    }

    pub fn scene(&self, id: SceneId) -> Option<&SceneDefinition> {
        self.project.scene(id)
    }

    pub fn property_schemas<'a>(
        &'a self,
        item: &'a TimelineItem,
        effect_id: Option<EffectInstanceId>,
    ) -> Vec<&'a PropertySchema> {
        property_schemas(self.project.scene_definitions(), item, effect_id)
    }

    /// Property metadata for sampled UI values, independent of authored value storage.
    pub fn property_schema(&self, address: &PropertyAddress) -> Option<&PropertySchema> {
        resolve_property_schema(
            self.project.scene_definitions(),
            self.item(address.item_id())?,
            address.effect_id(),
            address.property_id(),
        )
    }

    pub fn scalar_schema(&self, address: &ScalarAddress) -> Option<&ScalarSchema> {
        self.property_schema(address.property())?
            .scalar(address.coord())
    }

    pub fn property_reader<'a>(&'a self, item: &'a TimelineItem, time: Time) -> PropertyReader<'a> {
        PropertyReader {
            item,
            bindings: self.active_scene_variables(),
            time,
        }
    }

    /// Capture a whole owner for creation defaults.
    pub fn sample_properties(
        &self,
        item: &TimelineItem,
        effect_id: Option<EffectInstanceId>,
        time: Time,
    ) -> Option<crate::project::SampledProperties> {
        crate::project::evaluation::scene::properties::resolve_properties(
            &self.active_scene_variables(),
            item,
            effect_id,
            &self.property_schemas(item, effect_id),
            Some(time),
            None,
            &mut Vec::new(),
        )
    }

    /// Layer ranges for the item's capture inputs, using authored initial values
    /// and current scene bindings rather than the playhead.
    pub fn render_result_ranges(
        &self,
        item: &TimelineItem,
    ) -> Vec<crate::project::RenderResultSettings> {
        let bindings = self.active_scene_variables();
        let mut ranges = Vec::new();
        let mut add_inputs = |effect, inputs: &[crate::plugin::TextureInput]| {
            for input in inputs {
                let crate::plugin::TextureInput::RenderResult {
                    start_offset,
                    end_offset,
                    hide_original,
                    ..
                } = input
                else {
                    continue;
                };
                let settings = crate::project::RenderResultSettings::read(
                    start_offset,
                    end_offset,
                    hide_original,
                    |id| {
                        let schema = resolve_property_schema(
                            self.project.scene_definitions(),
                            item,
                            effect,
                            id,
                        )?;
                        let address = ScalarAddress::single(item.id(), effect, id);
                        bindings.resolve_scalar(item, &address, schema, None, None, &mut Vec::new())
                    },
                );
                if let Some(settings) = settings {
                    ranges.push(settings);
                }
            }
        };
        if let Some(schema) = item.schema() {
            add_inputs(None, schema.inputs());
        }
        for effect in item.effects() {
            add_inputs(Some(effect.id()), effect.schema().inputs());
        }
        ranges
    }

    /// Resolve scene bindings and sample animation at the given scene time.
    pub fn property_value_at(&self, address: &ScalarAddress, time: Time) -> Option<ScalarValue> {
        let item = self.item(address.item_id())?;
        let schema = self.property_schema(address.property())?;
        self.property_reader(item, time)
            .value(address.effect_id(), schema, address.coord())
    }

    fn active_scene_variables(&self) -> SceneBindings<'_> {
        SceneBindings::new(&self.evaluations, self.active_scene())
    }

    pub fn playhead(&self) -> Frame {
        self.position.frame(self.frame_rate())
    }

    pub fn playhead_time(&self) -> Time {
        self.position.time(self.frame_rate())
    }

    /// The user's explicit selection in layer and start order, independent of playhead position.
    /// Iterate the selection without allocating or imposing timeline order.
    pub fn selected_items(&self) -> impl Iterator<Item = (LayerId, &TimelineItem)> {
        self.selection
            .iter()
            .filter_map(|&id| Some((self.item_layer(id)?, self.item(id)?)))
    }

    pub fn selected_item_ids(&self) -> Vec<ItemId> {
        let mut ids = self.selection.iter().copied().collect::<Vec<_>>();
        ids.sort_unstable_by_key(|id| {
            (
                self.item_layer(*id).map(LayerId::get),
                self.item(*id).map(TimelineItem::start),
                *id,
            )
        });
        ids
    }

    pub fn is_item_selected(&self, id: ItemId) -> bool {
        self.selection.contains(&id)
    }

    pub fn binding_for(&self, address: &ScalarAddress) -> Option<&crate::project::SceneVariable> {
        self.active_scene().binding_for(address)
    }

    pub fn binding_counts(&self) -> HashMap<&str, usize> {
        self.active_scene().binding_counts()
    }

    pub fn item(&self, id: ItemId) -> Option<&TimelineItem> {
        self.active_document().item(id)
    }

    pub fn item_layer(&self, id: ItemId) -> Option<LayerId> {
        self.active_document().item_layer(id)
    }

    pub fn items_on_layer(&self, layer: LayerId) -> Vec<&TimelineItem> {
        self.active_document().items_on_layer(layer).collect()
    }

    /// Items intersecting the half-open time interval, in playback order.
    pub fn items_in_time_range(
        &self,
        layer: LayerId,
        start: Time,
        end: Time,
    ) -> impl Iterator<Item = &TimelineItem> {
        self.active_document()
            .items_in_time_range(layer, start, end)
    }

    pub fn item_at(&self, layer: LayerId, frame: Frame) -> Option<&TimelineItem> {
        self.active_document().item_at(layer, frame)
    }

    pub fn layer_end(&self, layer: LayerId) -> Frame {
        self.active_document()
            .items_on_layer(layer)
            .next_back()
            .map_or(Frame::ZERO, TimelineItem::end_exclusive)
    }

    pub fn last_occupied_layer(&self) -> Option<LayerId> {
        self.active_document().last_occupied_layer()
    }

    pub fn hidden_layer_ids(&self) -> &HashSet<LayerId> {
        self.active_scene().hidden_layer_ids()
    }

    pub fn can_move_effect(
        &self,
        item_id: ItemId,
        effect_id: EffectInstanceId,
        offset: i32,
    ) -> bool {
        self.effect_move_target(item_id, effect_id, offset)
            .is_some()
    }

    pub fn items_with_layers(&self) -> Vec<(LayerId, &TimelineItem)> {
        self.active_document().items_with_layers()
    }

    pub fn end_frame_exclusive(&self) -> Frame {
        self.active_document().end_frame_exclusive()
    }
}

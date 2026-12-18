//! Scene definitions, arguments, calculations, and instance stretching.
mod argument;
mod error;
pub use error::{SceneValidationError, SceneVariableEditError};
mod binding;
mod calculation;
mod graph;
mod stretch;
mod variable;
use std::{
    collections::HashSet,
    sync::{Arc, OnceLock, Weak},
};

pub use self::{
    argument::{SceneArgument, SceneArgumentNumericSettings},
    calculation::{SceneCalculation, SceneCalculationInput},
    variable::{SceneVariable, SceneVariablePreset},
};
pub(crate) use self::{
    binding::validate_binding,
    graph::{scene_reaches, validate_scenes},
    stretch::{AnimationExtension, SceneStretchPlan},
};
use crate::{
    project::{
        ItemId, LayerId, SceneId, TimelineDocument, TimelineItem,
        model::{ProjectSettingsError, document::ItemChange, retime_frame},
    },
    property::PropertySchema,
    time::{Frame, FrameRate, Time},
};

#[derive(Clone)]
pub struct SceneDefinition {
    id: SceneId,
    name: String,
    variables: Arc<SceneVariables>,
    document: Arc<TimelineDocument>,
    stretch_point: Frame,
}

/// The dependency plan belongs to exactly one copy-on-write set of variables.
struct SceneVariables {
    values: Vec<SceneVariable>,
    plan: OnceLock<Result<calculation::VariablePlan, SceneValidationError>>,
}

/// A revision identifies one shared set of definitions, including across Undo branches.
/// Holding a revision never keeps the definitions alive. Arc::make_mut detaches the
/// weak reference on writes even when there are no other snapshots.
pub(crate) struct VariableRevision(Weak<SceneVariables>);

impl VariableRevision {
    pub(crate) fn is_live(&self) -> bool {
        self.0.strong_count() > 0
    }
}

impl PartialEq for VariableRevision {
    fn eq(&self, other: &Self) -> bool {
        self.0.ptr_eq(&other.0)
    }
}

impl Eq for VariableRevision {}

impl Clone for SceneVariables {
    fn clone(&self) -> Self {
        Self {
            values: self.values.clone(),
            plan: OnceLock::new(),
        }
    }
}

impl SceneDefinition {
    pub fn id(&self) -> SceneId {
        self.id
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub(crate) fn rename(&mut self, name: &str) -> bool {
        if self.name == name || name.trim().is_empty() {
            return false;
        }
        self.name = name.to_owned();
        true
    }

    pub(crate) fn remove_scene_instances(&mut self, scene_id: SceneId) {
        let changes = self
            .items()
            .into_iter()
            .filter(|item| item.scene_id() == Some(scene_id))
            .map(|item| ItemChange::Remove(item.id()));
        let prepared = self
            .document()
            .prepare_item_changes(changes)
            .expect("collected scene instances must exist");
        if !prepared.is_empty() {
            self.document_mut().publish_item_edits(prepared);
        }
    }

    pub fn duration(&self) -> Frame {
        self.document.end_frame_exclusive().max(Frame::ONE)
    }

    pub fn stretch_point(&self) -> Frame {
        self.stretch_point
            .clamp(Frame::ZERO, self.duration() - Frame::ONE)
    }

    pub(crate) fn set_stretch_point(&mut self, point: Frame) -> bool {
        let point = point.clamp(Frame::ZERO, self.duration() - Frame::ONE);
        if self.stretch_point == point {
            return false;
        }
        self.stretch_point = point;
        true
    }

    /// Enumerate occupied placements without cloning or stretching their contents.
    pub(crate) fn active_stretched_item_ids(
        &self,
        instance: &TimelineItem,
        time: Time,
    ) -> Vec<ItemId> {
        self.document.active_source_item_ids_at_time(
            self.stretch(instance)
                .source_time(time, self.document.frame_rate()),
        )
    }

    pub(crate) fn stretch(&self, instance: &TimelineItem) -> SceneStretchPlan {
        SceneStretchPlan::new(self.duration(), instance.duration(), self.stretch_point)
    }

    pub fn items(&self) -> Vec<&TimelineItem> {
        self.document.items()
    }

    pub fn variables(&self) -> &[SceneVariable] {
        &self.variables.values
    }

    pub(crate) fn variable_revision(&self) -> VariableRevision {
        VariableRevision(Arc::downgrade(&self.variables))
    }

    fn variables_mut(&mut self) -> &mut Vec<SceneVariable> {
        let variables = Arc::make_mut(&mut self.variables);
        variables.plan.take();
        &mut variables.values
    }

    pub fn argument_schemas(&self) -> Vec<&PropertySchema> {
        self.variables()
            .iter()
            .filter_map(SceneVariable::as_argument)
            .map(SceneArgument::input_schema)
            .collect()
    }

    pub fn argument(&self, id: &str) -> Option<&SceneArgument> {
        self.variable(id)?.as_argument()
    }

    pub fn variable(&self, id: &str) -> Option<&SceneVariable> {
        self.variables().iter().find(|variable| variable.id() == id)
    }

    pub(crate) fn variable_mut(&mut self, id: &str) -> Option<&mut SceneVariable> {
        self.variables_mut()
            .iter_mut()
            .find(|variable| variable.id() == id)
    }

    pub fn is_empty(&self) -> bool {
        self.document.is_empty()
    }

    pub fn hidden_layer_ids(&self) -> &HashSet<LayerId> {
        self.document.hidden_layer_ids()
    }

    pub(crate) fn document(&self) -> &TimelineDocument {
        &self.document
    }

    pub(crate) fn retimed(&self, frame_rate: FrameRate) -> Result<Self, ProjectSettingsError> {
        let mut scene = self.clone();
        if self.document.frame_rate() != frame_rate {
            let stretch_point =
                retime_frame(self.stretch_point(), self.document.frame_rate(), frame_rate)?;
            scene.document = Arc::new(self.document.retimed(frame_rate)?);
            scene.set_stretch_point(stretch_point);
        }
        Ok(scene)
    }

    pub(crate) fn document_mut(&mut self) -> &mut TimelineDocument {
        Arc::make_mut(&mut self.document)
    }

    pub(crate) fn from_project(
        id: SceneId,
        name: String,
        variables: Vec<SceneVariable>,
        document: TimelineDocument,
    ) -> Self {
        let duration = document.end_frame_exclusive();
        let stretch_point = duration / 2;
        Self {
            id,
            name,
            variables: Arc::new(SceneVariables {
                values: variables,
                plan: OnceLock::new(),
            }),
            document: Arc::new(document),
            stretch_point,
        }
    }
}

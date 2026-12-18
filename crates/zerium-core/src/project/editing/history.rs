use std::{
    collections::{BTreeMap, HashSet, VecDeque, btree_map::Entry},
    sync::Arc,
};

use crate::{
    project::{
        ItemId, PropertyAddress, ScalarAddress, SceneId, TimelineEditError, TimelineEditor,
        TimelineItem,
        editing::PlayheadPosition,
        model::{TimelineProject, document::ItemChange},
    },
    time::{Frame, Time, clock},
};

/// Whether an authored project change requires rendering again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EditImpact {
    /// Only names and labels change; the rendered image and media stay the same.
    Names,
    /// Authored values change; the rendered image has to be redrawn.
    Values,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum HistoryKey {
    Property(PropertyAddress),
    AnimationStopValue(ScalarAddress, usize),
    AnimationStopInsertion(ScalarAddress, Frame),
    Gesture(u64),
    SceneName(SceneId),
    SceneStretchPoint,
    SceneVariableLabel(String),
    SceneArgumentSettings(String),
    SceneCalculationCode(String),
    SceneCalculationInputs(String),
}

/// The command's return value and the decision to record history are independent.
/// In particular, a successful no-op rolls back its transient changes.
pub(super) enum EditOutcome<T> {
    Commit(T),
    Rollback(T),
}

struct HistorySnapshot {
    project: Arc<TimelineProject>,
    scene_path: Vec<SceneId>,
    playhead: Frame,
    selection: HashSet<ItemId>,
    project_revision: u64,
    property_layout_revision: u64,
}

type ScopedHistoryKey = (SceneId, HistoryKey);

const HISTORY_LIMIT: usize = 100;
const HISTORY_COALESCE_INTERVAL: Time = Time::new(0.75).unwrap();

/// Timeline snapshots and their Undo groups for one editing session.
#[derive(Default)]
pub(crate) struct EditHistory {
    undo: VecDeque<HistorySnapshot>,
    redo: VecDeque<HistorySnapshot>,
    last_edit: Option<(ScopedHistoryKey, Time)>,
}

impl EditHistory {
    pub(crate) fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub(crate) fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub(crate) fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
        self.finish_group();
    }

    pub(crate) fn finish_group(&mut self) {
        self.last_edit = None;
    }

    fn push(history: &mut VecDeque<HistorySnapshot>, snapshot: HistorySnapshot) {
        if history.len() == HISTORY_LIMIT {
            history.pop_front();
        }
        history.push_back(snapshot);
    }

    fn record(&mut self, before: Option<HistorySnapshot>, key: Option<ScopedHistoryKey>) {
        if let Some(before) = before {
            Self::push(&mut self.undo, before);
        }
        self.redo.clear();
        self.last_edit = key.map(|key| (key, clock::now()));
    }

    fn undo(&mut self, current: HistorySnapshot) -> Option<HistorySnapshot> {
        let previous = self.undo.pop_back()?;
        Self::push(&mut self.redo, current);
        self.finish_group();
        Some(previous)
    }

    fn redo(&mut self, current: HistorySnapshot) -> Option<HistorySnapshot> {
        let next = self.redo.pop_back()?;
        Self::push(&mut self.undo, current);
        self.finish_group();
        Some(next)
    }

    pub(super) fn is_current_gesture(&self, scene: SceneId, origin: u64) -> bool {
        self.last_edit
            .as_ref()
            .is_some_and(|(key, _)| *key == (scene, HistoryKey::Gesture(origin)))
    }

    fn begins_group(&self, key: Option<&ScopedHistoryKey>) -> bool {
        let (Some(key), Some((previous, at))) = (key, &self.last_edit) else {
            return true;
        };
        // Pointer gestures stay grouped through pauses. Typing uses a timeout.
        key != previous
            || (!matches!(key.1, HistoryKey::Gesture(_))
                && clock::now() - *at > HISTORY_COALESCE_INTERVAL)
    }
}

impl TimelineEditor {
    fn history_snapshot(&self) -> HistorySnapshot {
        HistorySnapshot {
            project: self.project.clone(),
            scene_path: self.scene_path.clone(),
            playhead: self.playhead(),
            selection: self.selection.clone(),
            project_revision: self.revisions.project,
            property_layout_revision: self.revisions.property_layout,
        }
    }

    fn restore_history_snapshot(&mut self, snapshot: HistorySnapshot) {
        let location_changed = self.scene_path != snapshot.scene_path;
        let frame_rate_changed =
            self.frame_rate() != snapshot.project.main_scene().document().frame_rate();
        self.project = snapshot.project;
        self.scene_path = snapshot
            .scene_path
            .into_iter()
            .take_while(|id| self.project.scene(*id).is_some())
            .collect();
        let playhead = if location_changed || frame_rate_changed {
            snapshot.playhead
        } else {
            self.playhead()
        };
        self.selection = snapshot.selection;
        self.revisions.project = snapshot.project_revision;
        self.revisions.property_layout = snapshot.property_layout_revision;
        self.position = PlayheadPosition::Stopped(playhead);
        self.advance_edit_revision();
        self.advance_render_revision();
    }

    pub fn undo(&mut self) -> bool {
        let current = self.history_snapshot();
        let Some(snapshot) = self.history.undo(current) else {
            return false;
        };
        self.restore_history_snapshot(snapshot);
        true
    }

    pub fn redo(&mut self) -> bool {
        let current = self.history_snapshot();
        let Some(snapshot) = self.history.redo(current) else {
            return false;
        };
        self.restore_history_snapshot(snapshot);
        true
    }

    pub fn finish_history_group(&mut self) {
        self.history.finish_group();
    }

    fn history_key(&self, key: Option<HistoryKey>) -> Option<ScopedHistoryKey> {
        self.active_gesture
            .map(HistoryKey::Gesture)
            .or(key)
            .map(|key| (self.active_scene_id(), key))
    }

    fn finish_project_edit(
        &mut self,
        before: Option<HistorySnapshot>,
        key: Option<ScopedHistoryKey>,
        impact: EditImpact,
    ) {
        self.history.record(before, key);
        self.advance_project_revision(impact);
    }

    /// Fast path for validated item-only changes: no whole-project rollback copy.
    pub(crate) fn commit_item_batch(
        &mut self,
        key: Option<HistoryKey>,
        changes: impl IntoIterator<Item = ItemChange>,
    ) -> Result<bool, TimelineEditError> {
        let prepared = self.active_document().prepare_item_changes(changes)?;
        if prepared.is_empty() {
            return Ok(false);
        }
        let key = self.history_key(key);
        let before = self
            .history
            .begins_group(key.as_ref())
            .then(|| self.history_snapshot());
        self.active_document_mut().publish_item_edits(prepared);
        self.finish_project_edit(before, key, EditImpact::Values);
        Ok(true)
    }

    /// Apply validated item changes inside an edit that already owns history.
    pub(crate) fn apply_item_changes(
        &mut self,
        changes: impl IntoIterator<Item = ItemChange>,
    ) -> Result<bool, TimelineEditError> {
        let prepared = self.active_document().prepare_item_changes(changes)?;
        if prepared.is_empty() {
            return Ok(false);
        }
        self.active_document_mut().publish_item_edits(prepared);
        Ok(true)
    }

    pub(crate) fn prepare_item_edit(&self, id: ItemId) -> Result<TimelineItem, TimelineEditError> {
        self.item(id)
            .cloned()
            .ok_or(TimelineEditError::ItemNotFound(id))
    }

    /// Multiple leaf edits of one item must share the same detached copy.
    pub(crate) fn item_edit_for<'a>(
        &self,
        edits: &'a mut BTreeMap<ItemId, TimelineItem>,
        id: ItemId,
    ) -> Option<&'a mut TimelineItem> {
        Some(match edits.entry(id) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => entry.insert(self.item(id)?.clone()),
        })
    }

    pub(crate) fn commit_item_edits(
        &mut self,
        key: Option<HistoryKey>,
        edits: impl IntoIterator<Item = TimelineItem>,
    ) -> Result<bool, TimelineEditError> {
        self.commit_item_batch(
            key,
            edits
                .into_iter()
                .map(|item| ItemChange::Replace { item, layer: None }),
        )
    }

    pub(super) fn edit_project<T>(
        &mut self,
        impact: EditImpact,
        key: Option<HistoryKey>,
        update: impl FnOnce(&mut Self) -> EditOutcome<T>,
    ) -> T {
        let before = self.history_snapshot();
        let key = self.history_key(key);
        let begins_group = self.history.begins_group(key.as_ref());
        // These live fields must roll back on failure but do not belong in Undo.
        let position = self.position;
        let media_cache = self.media_cache.clone();
        let render_revision = self.revisions.render;
        match update(self) {
            EditOutcome::Commit(value) => {
                self.finish_project_edit(begins_group.then_some(before), key, impact);
                value
            }
            EditOutcome::Rollback(value) => {
                self.project = before.project;
                self.scene_path = before.scene_path;
                self.selection = before.selection;
                self.revisions.property_layout = before.property_layout_revision;
                self.position = position;
                self.media_cache = media_cache;
                self.revisions.render = render_revision;
                value
            }
        }
    }

    /// For commands where every success creates an edit.
    pub(super) fn try_edit_project<T, E>(
        &mut self,
        impact: EditImpact,
        key: Option<HistoryKey>,
        update: impl FnOnce(&mut Self) -> Result<T, E>,
    ) -> Result<T, E> {
        self.edit_project(impact, key, |editor| match update(editor) {
            result @ Ok(_) => EditOutcome::Commit(result),
            result @ Err(_) => EditOutcome::Rollback(result),
        })
    }

    pub(super) fn edit_project_option<T>(
        &mut self,
        impact: EditImpact,
        key: Option<HistoryKey>,
        update: impl FnOnce(&mut Self) -> Option<T>,
    ) -> Option<T> {
        self.edit_project(impact, key, |editor| match update(editor) {
            result @ Some(_) => EditOutcome::Commit(result),
            None => EditOutcome::Rollback(None),
        })
    }

    pub(super) fn edit_project_if_changed(
        &mut self,
        impact: EditImpact,
        key: Option<HistoryKey>,
        update: impl FnOnce(&mut Self) -> bool,
    ) -> bool {
        self.edit_project(impact, key, |editor| match update(editor) {
            true => EditOutcome::Commit(true),
            false => EditOutcome::Rollback(false),
        })
    }
}

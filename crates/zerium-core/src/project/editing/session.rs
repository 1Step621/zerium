use std::collections::HashSet;

use crate::{
    project::{
        ItemId, ProjectResolution, SceneId, TimelineEditor, TimelineItem,
        editing::PlayheadPosition, model::TimelineProject,
    },
    time::{Frame, FrameRate, Time},
};

// Editor session, selection, and navigation.
impl TimelineEditor {
    pub fn reset(&mut self, resolution: ProjectResolution, frame_rate: FrameRate, playhead: Frame) {
        self.replace_project(TimelineProject::empty(frame_rate, resolution), playhead);
    }

    /// Scope-local state must be reset together whenever navigation changes documents.
    pub(crate) fn reset_scene_session(&mut self) {
        self.selection.clear();
        self.position = PlayheadPosition::Stopped(Frame::ZERO);
    }

    fn finish_scene_navigation(&mut self) {
        self.reset_scene_session();
        self.history.finish_group();
        self.advance_edit_revision();
        self.advance_render_revision();
    }

    /// Select a scene directly, independent of the previous nesting path.
    pub fn switch_scene(&mut self, id: SceneId) -> bool {
        if self.active_scene_id() == id || self.scene(id).is_none() {
            return false;
        }
        self.scene_path.clear();
        if id != self.main_scene_id() {
            self.scene_path.push(id);
        }
        self.finish_scene_navigation();
        true
    }

    /// Follow a placed scene while retaining the parent for navigation and Undo.
    pub fn enter_scene(&mut self, item: ItemId) -> bool {
        let Some(id) = self.item(item).and_then(TimelineItem::scene_id) else {
            return false;
        };
        self.scene_path.push(id);
        self.finish_scene_navigation();
        true
    }

    pub fn set_playback_time(&mut self, time: Time) -> bool {
        if time < Time::ZERO {
            return false;
        }
        let position = PlayheadPosition::Playing(time);
        if self.position == position {
            return false;
        }
        self.position = position;
        self.advance_render_revision();
        true
    }

    pub fn select(&mut self, id: ItemId) -> bool {
        if self.item(id).is_none() {
            return false;
        }
        self.replace_selection(HashSet::from([id]))
    }

    pub fn toggle_item_selection(&mut self, id: ItemId) -> bool {
        if self.item(id).is_none() {
            return false;
        }
        if !self.selection.remove(&id) {
            self.selection.insert(id);
        }
        true
    }

    pub fn select_items(&mut self, mut ids: HashSet<ItemId>) -> bool {
        ids.retain(|id| self.item(*id).is_some());
        self.replace_selection(ids)
    }

    fn replace_selection(&mut self, ids: HashSet<ItemId>) -> bool {
        if self.selection == ids {
            return false;
        }
        self.selection = ids;
        true
    }

    pub fn set_playhead(&mut self, frame: Frame) -> bool {
        let position = PlayheadPosition::Stopped(frame.clamp(Frame::ZERO, Frame::MAX_POSITION));
        if self.position == position {
            return false;
        }
        self.position = position;
        self.advance_render_revision();
        true
    }
}

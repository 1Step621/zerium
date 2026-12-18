//! Lifetime validation and undo grouping shared by continuous edits.

use crate::project::{SceneId, TimelineEditError, TimelineEditor};

/// Identifies the editor lifetime in which an edit was resolved. Undo and scene
/// navigation invalidate old targets even when they return to the same document.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct EditContext {
    revision: u64,
    scene_id: SceneId,
}

impl EditContext {
    pub fn is_current(self, editor: &TimelineEditor) -> bool {
        self == editor.edit_context()
    }
}

impl TimelineEditor {
    pub fn edit_context(&self) -> EditContext {
        EditContext {
            revision: self.revisions.edit,
            scene_id: self.active_scene_id(),
        }
    }

    pub fn begin_edit_gesture(&self) -> EditSession {
        let context = self.edit_context();
        EditSession {
            context,
            origin: context.revision,
        }
    }

    pub fn edit_gesture(
        &mut self,
        gesture: &mut EditSession,
        update: impl FnOnce(&mut Self),
    ) -> bool {
        self.update_edit_session(gesture, |editor| {
            let before = editor.edit_context();
            update(editor);
            before != editor.edit_context()
        })
    }
}

/// The first revision identifies the undo group. The current revision advances
/// with successful changes and expires after an unrelated edit or navigation.
pub struct EditSession {
    context: EditContext,
    origin: u64,
}

impl EditSession {
    pub fn is_current(&self, editor: &TimelineEditor) -> bool {
        self.context.is_current(editor)
            && (self.origin == self.context.revision
                || editor
                    .history
                    .is_current_gesture(self.context.scene_id, self.origin))
    }
}

impl TimelineEditor {
    pub(crate) fn update_edit_session(
        &mut self,
        session: &mut EditSession,
        update: impl FnOnce(&mut Self) -> bool,
    ) -> bool {
        self.try_update_edit_session(session, |editor| Ok(update(editor)))
            .unwrap_or(false)
    }

    pub(crate) fn try_update_edit_session(
        &mut self,
        session: &mut EditSession,
        update: impl FnOnce(&mut Self) -> Result<bool, TimelineEditError>,
    ) -> Result<bool, TimelineEditError> {
        if !session.is_current(self) || self.active_gesture.is_some() {
            return Err(TimelineEditError::StaleEdit);
        }
        self.active_gesture = Some(session.origin);
        let result = update(self);
        self.active_gesture = None;
        let changed = result?;
        if changed {
            session.context = self.edit_context();
        }
        Ok(changed)
    }
}

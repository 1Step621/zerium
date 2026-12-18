//! Update the editor Entity and notify when the domain reports a change.
//!
//! Callbacks use the supplied editor directly, without re-reading its Entity.
use gpui::{App, Entity};
use zerium_core::project::TimelineEditor;

pub(crate) trait TimelineEditorEntityExt {
    fn try_update_if_changed<E>(
        &self,
        cx: &mut App,
        update: impl FnOnce(&mut TimelineEditor) -> Result<bool, E>,
    ) -> Result<bool, E>;

    fn update_if_changed(
        &self,
        cx: &mut App,
        update: impl FnOnce(&mut TimelineEditor) -> bool,
    ) -> bool;
}

impl TimelineEditorEntityExt for Entity<TimelineEditor> {
    fn try_update_if_changed<E>(
        &self,
        cx: &mut App,
        update: impl FnOnce(&mut TimelineEditor) -> Result<bool, E>,
    ) -> Result<bool, E> {
        self.update(cx, |editor, cx| {
            let result = update(editor);
            if let Ok(true) = result {
                cx.notify();
            }
            result
        })
    }

    fn update_if_changed(
        &self,
        cx: &mut App,
        update: impl FnOnce(&mut TimelineEditor) -> bool,
    ) -> bool {
        self.update(cx, |editor, cx| {
            let changed = update(editor);
            if changed {
                cx.notify();
            }
            changed
        })
    }
}

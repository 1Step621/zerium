use std::ops::Range;

use gpui::{Context, MouseDownEvent, Pixels, Window};
use zerium_core::{project::TimelineEditor, time::Frame};

use super::selection::SelectionTarget;
use crate::ui::panels::timeline::Timeline;

impl Timeline {
    pub(in crate::ui::panels::timeline) fn time_selection_limit(
        editor: &TimelineEditor,
    ) -> Option<Frame> {
        if editor.active_scene_id() != editor.main_scene_id() {
            return None;
        }
        let end = editor.end_frame_exclusive();
        (end > Frame::ZERO).then_some(end)
    }

    pub(in crate::ui::panels::timeline) fn sync_time_selection(&mut self, editor: &TimelineEditor) {
        if self.viewport.frame_rate() != editor.frame_rate() {
            self.clear_time_selection();
            return;
        }
        if let Some(range) = &mut self.time_selection {
            range.end = range.end.min(editor.end_frame_exclusive());
            if range.is_empty() {
                self.clear_time_selection();
            }
        }
    }

    pub(crate) fn selected_range(&self) -> Option<Range<Frame>> {
        self.time_selection.clone()
    }

    pub(crate) fn clear_time_selection(&mut self) -> bool {
        let dragging = self
            .selection_drag
            .take_if(|selection| selection.is_time_range())
            .is_some();
        self.time_selection.take().is_some() || dragging
    }

    pub(crate) fn begin_time_selection(
        &mut self,
        fixed_edge: Option<Frame>,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.stop_playback(cx);
        let anchor = fixed_edge
            .unwrap_or_else(|| self.ruler_frame(event.position.x, event.modifiers.alt, window, cx));
        self.begin_selection(SelectionTarget::TimeRange { anchor }, event, cx);
    }

    fn ruler_frame(
        &self,
        x: Pixels,
        unsnapped: bool,
        window: &Window,
        cx: &Context<Self>,
    ) -> Frame {
        let frame = self.pointer_frame(f32::from(x), window);
        if unsnapped {
            frame
        } else {
            self.snap_frame(frame, &[], cx)
        }
    }

    pub(super) fn apply_time_selection(
        &mut self,
        anchor: Frame,
        x: Pixels,
        unsnapped: bool,
        window: &Window,
        cx: &Context<Self>,
    ) {
        let Some(limit) = Self::time_selection_limit(self.editor.read(cx)) else {
            return;
        };
        let frame = self.ruler_frame(x, unsnapped, window, cx);
        // A drag always selects at least one frame, even at the end of the timeline.
        let start = anchor.min(frame).clamp(Frame::ZERO, limit - Frame::ONE);
        let end = anchor.max(frame).clamp(start + Frame::ONE, limit);
        self.time_selection = Some(start..end);
    }
}

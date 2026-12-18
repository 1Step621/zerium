//! Timing edits shared by text rows and audio clips.
use zerium_core::project::ItemInterval;

use super::*;

impl PlacementPanel {
    pub(super) fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ids = self
            .rows(cx)
            .iter()
            .map(|row| row.address.item_id())
            .collect::<Vec<_>>();
        self.reset_rows(cx);
        if !ids.is_empty() {
            self.transport
                .update(cx, |transport, cx| transport.stop_in_place(cx));
            self.editor
                .update_if_changed(cx, |editor| editor.remove_items(&ids));
        }
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// A stamp and any displaced rows are one undoable edit.
    pub(in crate::ui) fn stamp(&mut self, cx: &mut Context<Self>) -> bool {
        let rows = self.rows(cx);
        let Some((index, step)) = self.current_stamp(&rows) else {
            return false;
        };
        let frame = self.editor.read(cx).playhead();
        let row = &rows[index];
        let next = if index + 1 < rows.len() {
            (index + 1, Stamp::Start)
        } else {
            (index, Stamp::Done)
        };
        let (start, mut end, next) = match step {
            Stamp::Start if matches!(row.value, RowValue::Audio(_)) => {
                (frame, frame + (row.end - row.start), next)
            }
            Stamp::Start => {
                let start = index
                    .checked_sub(1)
                    .map_or(frame, |prev| frame.max(rows[prev].end));
                let end = if start < row.end {
                    row.end
                } else {
                    start + (row.end - row.start)
                };
                (start, end, (index, Stamp::End))
            }
            Stamp::End => (row.start, frame.max(row.start + Frame::ONE), next),
            Stamp::Done => return false,
        };

        let mut intervals = vec![ItemInterval {
            item_id: row.address.item_id(),
            start,
            duration: end - start,
        }];
        for following in &rows[index + 1..] {
            if following.start >= end {
                break;
            }
            let duration = following.end - following.start;
            intervals.push(ItemInterval {
                item_id: following.address.item_id(),
                start: end,
                duration,
            });
            end = end + duration;
        }
        match self
            .editor
            .try_update_if_changed(cx, |editor| editor.set_item_intervals(intervals))
        {
            Ok(_) => {
                let (index, stamp) = next;
                let id = rows[index].address.item_id();
                self.stamp = Some((id, stamp));
                self.editor
                    .update_if_changed(cx, |editor| editor.select(id));
                self.scroll.scroll_to_item(index);
                self.error = None;
            }
            Err(error) => self.error = Some(error.to_string()),
        }
        cx.notify();
        true
    }
}

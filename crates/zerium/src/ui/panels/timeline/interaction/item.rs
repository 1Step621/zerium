use gpui::{App, Context, Modifiers, MouseDownEvent, Pixels, Point, Window};
use zerium_core::{
    project::{ItemId, ItemMoveEdit, ResizeEdge, ResizeMode},
    time::Frame,
};

use super::DragEdit;
use crate::{
    app::project::TimelineEditorEntityExt as _,
    ui::panels::timeline::{LAYER_HEIGHT, Timeline, time_grid},
};

impl Timeline {
    pub(in crate::ui::panels::timeline) fn prepare_item_drag(
        &mut self,
        item_id: ItemId,
        additive: bool,
        cx: &mut Context<Self>,
    ) {
        self.drag = None;
        self.stop_selection = None;
        self.cursor_layer = self.editor.read(cx).item_layer(item_id);
        self.editor.update_if_changed(cx, |editor| {
            editor.finish_history_group();
            !additive && !editor.is_item_selected(item_id) && editor.select(item_id)
        });
        cx.stop_propagation();
    }

    pub(in crate::ui::panels::timeline) fn begin_item_interaction(
        &mut self,
        item_id: ItemId,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_handle.focus(window, cx);
        self.prepare_item_drag(item_id, event.modifiers.shift, cx);
        let Some(layer) = self.cursor_layer else {
            return;
        };
        let editor = self.editor.read(cx);
        let ids = if editor.is_item_selected(item_id) {
            editor.selected_item_ids()
        } else {
            vec![item_id]
        };
        self.drag = editor
            .begin_item_move(&ids, event.modifiers.control)
            .map(|edit| DragEdit::Move {
                edit,
                origin: event.position,
                layer,
                snap_playhead: editor.playhead(),
            });
    }

    pub(in crate::ui::panels::timeline) fn begin_resize_drag(
        &mut self,
        item_id: ItemId,
        edge: ResizeEdge,
        mode: ResizeMode,
        cx: &mut Context<Self>,
    ) {
        let editor = self.editor.read(cx);
        let ids = editor.selected_item_ids();
        self.drag = editor
            .begin_item_resize(&ids, item_id, edge, mode)
            .map(DragEdit::Resize);
    }

    pub(super) fn move_items(
        &self,
        edit: &mut ItemMoveEdit,
        delta: Point<Pixels>,
        modifiers: Modifiers,
        snap_playhead: Frame,
        cx: &mut Context<Self>,
    ) {
        let dx = f32::from(delta.x);
        let dy = f32::from(delta.y);
        let lock_time = modifiers.shift && dy.abs() > dx.abs();
        let lock_layer = modifiers.shift && !lock_time;
        let frames = if lock_time {
            Frame::ZERO
        } else {
            Frame::new((f64::from(dx) / self.viewport.pixels_per_frame()).round() as i64)
        };
        let layers = if lock_layer {
            0
        } else {
            (dy / LAYER_HEIGHT).round() as i64
        };
        let (mut frames, layers) = edit.clamp_delta(frames, layers);
        if !modifiers.alt && !lock_time {
            let editor = self.editor.read(cx);
            frames = frames.saturating_add(time_grid::snap_frame_offset(
                &edit.moving_edges(frames),
                editor,
                snap_playhead,
                &edit.moving_item_ids(),
                self.viewport.pixels_per_second(),
            ));
        }
        self.editor
            .update_if_changed(cx, |editor| editor.move_items(edit, frames, layers));
    }

    pub(crate) fn snap_frame(
        &self,
        frame: Frame,
        excluded_items: &[ItemId],
        cx: &Context<Self>,
    ) -> Frame {
        let editor = self.editor.read(cx);
        let offset = time_grid::snap_frame_offset(
            &[frame],
            editor,
            editor.playhead(),
            excluded_items,
            self.viewport.pixels_per_second(),
        );
        frame.saturating_add(offset)
    }

    pub(crate) fn can_split_selected_items(&self, cx: &App) -> bool {
        let editor = self.editor.read(cx);
        editor.can_split_items(&editor.selected_item_ids(), editor.playhead())
    }

    pub(crate) fn split_selected_items(&mut self, cx: &mut Context<Self>) {
        let at = self.editor.read(cx).playhead();
        if !self.can_split_selected_items(cx) {
            return;
        }
        self.transport.update(cx, |transport, cx| {
            transport.stop_in_place(cx);
            transport.set_playhead(at, cx);
        });
        self.finish_pointer_drag(cx);
        self.editor.update_if_changed(cx, |editor| {
            let ids = editor.selected_item_ids();
            editor.split_items(&ids, at)
        });
    }

    pub(crate) fn remove_item(&mut self, item_id: ItemId, cx: &mut Context<Self>) {
        self.stop_playback(cx);
        self.editor
            .update_if_changed(cx, |editor| editor.remove_items(&[item_id]));
    }

    pub(crate) fn remove_selected_item(&mut self, cx: &mut Context<Self>) {
        self.stop_playback(cx);
        self.editor.update_if_changed(cx, |editor| {
            let ids = editor.selected_item_ids();
            editor.remove_items(&ids)
        });
    }
}

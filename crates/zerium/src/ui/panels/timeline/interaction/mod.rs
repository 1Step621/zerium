//! Pointer interactions and their retained drag state.
pub(crate) mod clipboard;
pub(crate) mod context_menu;
pub(crate) mod drop;
mod item;
mod navigation;
pub(crate) mod playback;
pub(crate) mod scene;
pub(super) mod selection;
mod stretch;
mod time_range;

use gpui::{
    App, Context, CursorStyle, DragMoveEvent, Empty, Entity, EntityId, Modifiers, MouseButton,
    Pixels, Point, Render, Window, prelude::*,
};

use zerium_core::{
    project::{
        EditSession, ItemId, ItemMoveEdit, ItemResizeEdit, LayerId, PocketId, PocketTarget,
        TimelineEditor,
    },
    time::Frame,
};

use crate::{
    app::project::TimelineEditorEntityExt as _,
    ui::{
        panels::{animation::StopDrag, timeline::Timeline},
        workspace::ItemDrag,
    },
};

/// The pane retains the edit when virtualized rows are replaced during a drag.
#[derive(Clone, Copy)]
pub(super) struct DragSource {
    pane: EntityId,
}

impl DragSource {
    pub(super) fn new(cx: &Context<Timeline>) -> Self {
        Self {
            pane: cx.entity_id(),
        }
    }

    pub(super) fn active(cx: &Context<Timeline>) -> bool {
        cx.active_drag_value::<Self>()
            .is_some_and(|source| source.pane == cx.entity_id())
    }

    pub(super) fn preview(&self, cx: &mut App) -> Entity<Self> {
        cx.stop_propagation();
        cx.new(|_| *self)
    }
}

impl Render for DragSource {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

pub(super) enum DragEdit {
    Move {
        edit: ItemMoveEdit,
        origin: Point<Pixels>,
        layer: LayerId,
        snap_playhead: Frame,
    },
    Resize(ItemResizeEdit),
    Stop(StopDrag),
    Stretch(EditSession),
}

impl DragEdit {
    pub(super) fn is_current(&self, editor: &TimelineEditor) -> bool {
        match self {
            Self::Move { edit, .. } => edit.is_current(editor),
            Self::Resize(edit) => edit.is_current(editor),
            Self::Stop(drag) => drag.is_current(editor),
            Self::Stretch(gesture) => gesture.is_current(editor),
        }
    }
}

impl Timeline {
    pub(super) fn moving_faces(&self, cx: &App) -> Vec<super::ItemFace> {
        let Some(DragEdit::Move { edit, .. }) = &self.drag else {
            return Vec::new();
        };
        let editor = self.editor.read(cx);
        edit.moving_item_ids()
            .into_iter()
            .filter_map(|id| editor.item(id))
            .map(|item| super::ItemFace::new(editor, item))
            .collect()
    }

    pub(super) fn detached_items(&self, cx: &Context<Self>) -> Vec<ItemId> {
        if let Some(DragEdit::Move { edit, .. }) = &self.drag
            && ItemDrag::over_pocket(cx)
        {
            return edit.detached_item_ids();
        }
        Vec::new()
    }

    pub(crate) fn drop_in_pocket(
        &mut self,
        target: PocketTarget,
        cx: &mut Context<Self>,
    ) -> Option<PocketId> {
        let DragEdit::Move { edit, .. } = self.drag.take()? else {
            return None;
        };
        cx.notify();
        self.editor.update(cx, |editor, cx| {
            let id = editor.pocket_items(edit, target)?;
            cx.notify();
            Some(id)
        })
    }

    pub(super) fn release_pointer_drag(&mut self, cx: &mut Context<Self>) {
        // Mouse-up capture precedes the drop target's bubble handler. Let it
        // consume the current gesture before clearing the timeline's drag.
        if ItemDrag::from_timeline(cx) {
            let timeline = cx.entity();
            cx.defer(move |cx| timeline.update(cx, |this, cx| this.finish_pointer_drag(cx)));
        } else {
            self.finish_pointer_drag(cx);
        }
    }

    pub(super) fn finish_pointer_drag(&mut self, cx: &mut Context<Self>) {
        self.finish_playhead_scrub(cx);
        if self.drag.take().is_some() {
            cx.notify();
        }
    }

    pub(super) fn refresh_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if (DragSource::active(cx) || (ItemDrag::from_timeline(cx) && !ItemDrag::over_pocket(cx)))
            && window.pressed_mouse_button() == Some(MouseButton::Left)
        {
            self.update_drag(window.mouse_position(), window.modifiers(), window, cx);
        }
    }

    pub(super) fn drag_moved(
        &mut self,
        event: &DragMoveEvent<DragSource>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.drag(cx).pane != cx.entity_id() {
            return;
        }
        if event.event.pressed_button != Some(MouseButton::Left) {
            self.finish_pointer_drag(cx);
        } else {
            self.update_drag(event.event.position, event.event.modifiers, window, cx);
        }
    }

    pub(super) fn update_drag(
        &mut self,
        position: Point<Pixels>,
        modifiers: Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(mut drag) = self.drag.take() else {
            return;
        };
        if !drag.is_current(self.editor.read(cx)) {
            cx.notify();
            return;
        }
        let pointer = || self.pointer_frame(f32::from(position.x), window);
        let cursor = match &mut drag {
            DragEdit::Move {
                edit,
                origin,
                snap_playhead,
                ..
            } => {
                self.move_items(edit, position - *origin, modifiers, *snap_playhead, cx);
                CursorStyle::ClosedHand
            }
            DragEdit::Resize(edit) => {
                let mut frame = pointer();
                if !modifiers.alt {
                    frame = self.snap_frame(frame, &edit.moving_item_ids(), cx);
                }
                self.editor
                    .update_if_changed(cx, |editor| editor.resize_items(edit, frame));
                CursorStyle::ResizeLeftRight
            }
            DragEdit::Stop(stop) => {
                let frame = stop.clock.pattern_frame_at(pointer());
                let snap = (!modifiers.alt).then(|| self.viewport.pixels_per_second());
                if self
                    .editor
                    .update_if_changed(cx, |editor| stop.move_to(editor, frame, snap))
                    && let Some(selection) = &mut self.stop_selection
                {
                    selection.context = self.editor.read(cx).edit_context();
                }
                CursorStyle::ResizeLeftRight
            }
            DragEdit::Stretch(gesture) => {
                let mut frame = pointer();
                if !modifiers.alt {
                    frame = self.snap_frame(frame, &[], cx);
                }
                self.editor.update_if_changed(cx, |editor| {
                    editor.edit_gesture(gesture, |editor| {
                        editor.set_scene_stretch_point(editor.active_scene_id(), frame);
                    })
                });
                CursorStyle::ResizeLeftRight
            }
        };
        self.drag = Some(drag);
        cx.set_active_drag_cursor_style(cursor, window);
        cx.notify();
    }
}

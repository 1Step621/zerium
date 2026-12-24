use std::collections::HashSet;

use gpui::{
    Bounds, ClickEvent, Context, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    Point, Window, point, px, size,
};
use zerium_core::{
    project::{ItemId, LayerId, ScalarAddress},
    time::Frame,
};

use crate::{
    app::project::TimelineEditorEntityExt as _,
    ui::{
        components::selection::SelectionGesture,
        panels::timeline::{LAYER_HEIGHT, StopSelection, Timeline, TimelineRow, layer_scroll_base},
    },
};

pub(super) enum SelectionTarget {
    Items {
        layer_index: usize,
        baseline: HashSet<ItemId>,
    },
    Stops {
        address: ScalarAddress,
        stop: Option<usize>,
        baseline: StopSelection,
    },
    TimeRange {
        anchor: Frame,
    },
}

pub(in crate::ui::panels::timeline) struct SelectionDrag {
    button: MouseButton,
    gesture: SelectionGesture,
    target: SelectionTarget,
}

impl SelectionDrag {
    pub(super) fn is_time_range(&self) -> bool {
        matches!(self.target, SelectionTarget::TimeRange { .. })
    }
}

impl Timeline {
    pub(crate) fn begin_track_interaction(
        &mut self,
        layer_index: usize,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cursor_layer = Some(LayerId::new(layer_index as u64));
        if event.button == MouseButton::Left && !event.modifiers.control {
            self.stop_selection = None;
            self.begin_playhead_scrub(event, window, cx);
            return;
        }
        if let Some(TimelineRow::Property(row)) = self.row_at_position(event.position) {
            self.begin_stop_selection(row.address.clone(), None, event, cx);
            return;
        }
        self.stop_selection = None;
        let baseline = if event.modifiers.shift {
            self.editor
                .read(cx)
                .selected_item_ids()
                .into_iter()
                .collect()
        } else {
            HashSet::new()
        };
        self.begin_selection(
            SelectionTarget::Items {
                layer_index,
                baseline,
            },
            event,
            cx,
        );
    }

    pub(crate) fn begin_stop_selection(
        &mut self,
        address: ScalarAddress,
        stop: Option<usize>,
        event: &MouseDownEvent,
        cx: &mut Context<Self>,
    ) {
        let mut baseline = self.edit_stops(cx).clone();
        if !event.modifiers.shift {
            baseline.keys.clear();
        }
        self.begin_selection(
            SelectionTarget::Stops {
                address,
                stop,
                baseline,
            },
            event,
            cx,
        );
    }

    pub(super) fn begin_selection(
        &mut self,
        target: SelectionTarget,
        event: &MouseDownEvent,
        cx: &mut Context<Self>,
    ) {
        self.context_menu = None;
        self.selection_drag = Some(SelectionDrag {
            button: event.button,
            gesture: SelectionGesture::new(event.position),
            target,
        });
        cx.notify();
        cx.stop_propagation();
    }

    pub(crate) fn move_selection(
        &mut self,
        event: &MouseMoveEvent,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(drag) = &self.selection_drag else {
            return;
        };
        if event.pressed_button == Some(drag.button) {
            self.update_selection(event.position, event.modifiers.alt, window, cx);
        } else {
            self.selection_drag = None;
        }
        cx.notify();
        cx.stop_propagation();
    }

    pub(crate) fn finish_selection(
        &mut self,
        event: &MouseUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .selection_drag
            .as_ref()
            .is_none_or(|drag| drag.button != event.button)
        {
            return;
        }
        self.update_selection(event.position, event.modifiers.alt, window, cx);
        if let Some(drag) = self.selection_drag.take()
            && !drag.gesture.is_active()
        {
            let position = drag.gesture.origin();
            match (drag.button, drag.target) {
                (MouseButton::Right, SelectionTarget::Items { layer_index, .. }) => {
                    self.open_track_menu(layer_index, position, window, cx);
                }
                (MouseButton::Right, SelectionTarget::Stops { address, stop, .. }) => {
                    self.open_animation_context_menu(&address, stop, position, window, cx);
                }
                (MouseButton::Right, SelectionTarget::TimeRange { .. }) => {
                    self.open_range_menu(position, window, cx);
                }
                (_, SelectionTarget::Stops { baseline, .. }) => {
                    self.stop_selection = Some(baseline)
                }
                _ => {}
            }
        }
        cx.notify();
        cx.stop_propagation();
    }

    fn update_selection(
        &mut self,
        position: Point<Pixels>,
        unsnapped: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(drag) = &mut self.selection_drag else {
            return;
        };
        drag.gesture.update(position);
        if !drag.gesture.is_active() {
            return;
        }
        match &drag.target {
            SelectionTarget::Items { baseline, .. } => {
                let bounds = drag.gesture.bounds();
                let selected = baseline.clone();
                self.apply_item_marquee(bounds, selected, cx);
            }
            SelectionTarget::Stops { baseline, .. } => {
                let bounds = drag.gesture.bounds();
                let selection = baseline.clone();
                self.apply_stop_marquee(bounds, selection, cx);
            }
            SelectionTarget::TimeRange { anchor } => {
                let anchor = *anchor;
                self.apply_time_selection(anchor, position.x, unsnapped, window, cx);
            }
        }
    }

    pub(crate) fn marquee_bounds(&self) -> Option<Bounds<Pixels>> {
        let drag = self.selection_drag.as_ref()?;
        if drag.is_time_range() || !drag.gesture.is_active() {
            return None;
        }
        let bounds = drag.gesture.bounds().intersect(&self.track_bounds());
        (!bounds.is_empty()).then_some(bounds)
    }

    fn apply_item_marquee(
        &mut self,
        selection_bounds: Bounds<Pixels>,
        mut selected: HashSet<ItemId>,
        cx: &mut Context<Self>,
    ) {
        let track_bounds = self.track_bounds();
        let origin = track_bounds.origin + layer_scroll_base(&self.layer_scroll).offset();
        let editor = self.editor.read(cx);
        for (layer, item) in editor.items_with_layers() {
            let left = self.viewport.x_at_frame(item.start());
            let right = self.viewport.x_at_frame(item.end_exclusive());
            let top = self.rows.layer_row(layer) as f32 * LAYER_HEIGHT;
            let item_bounds = Bounds::new(
                origin + point(px(left), px(top)),
                size(px((right - left).max(1.)), px(LAYER_HEIGHT)),
            );
            if item_bounds.intersects(&track_bounds) && item_bounds.intersects(&selection_bounds) {
                selected.insert(item.id());
            }
        }
        self.editor
            .update_if_changed(cx, |editor| editor.select_items(selected));
    }

    pub(crate) fn clear_selection_on_double_click(
        &mut self,
        event: &ClickEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.click_count() < 2 {
            return;
        }
        self.stop_selection = None;
        self.editor
            .update_if_changed(cx, |editor| editor.select_items(HashSet::new()));
        self.animation_selection
            .update(cx, |selection, cx| selection.clear(cx));
    }
}

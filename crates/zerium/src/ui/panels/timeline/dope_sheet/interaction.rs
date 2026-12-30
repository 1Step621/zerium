use std::collections::HashSet;

use gpui::{Bounds, Context, Pixels, point, px, size};
use zerium_core::{
    project::{ScalarAddress, animation::StopValueSource},
    time::Frame,
};

use super::STOP_HIT_WIDTH;
use crate::{
    app::project::TimelineEditorEntityExt as _,
    ui::panels::{
        animation::StopDrag,
        timeline::{LAYER_HEIGHT, Timeline, interaction::DragEdit, layer_scroll_base},
    },
};

pub(crate) type StopKeys = HashSet<(ScalarAddress, usize)>;

#[derive(Clone)]
pub(crate) struct StopSelection {
    pub(crate) keys: StopKeys,
    pub(crate) context: zerium_core::project::EditContext,
}

impl StopSelection {
    fn new(editor: &zerium_core::project::TimelineEditor) -> Self {
        Self {
            keys: HashSet::new(),
            context: editor.edit_context(),
        }
    }

    pub(crate) fn validate(&mut self, editor: &zerium_core::project::TimelineEditor) {
        if !self.context.is_current(editor) {
            self.keys.clear();
            self.context = editor.edit_context();
        }
    }
}

impl Timeline {
    pub(crate) fn apply_stop_marquee(
        &mut self,
        bounds: Bounds<Pixels>,
        mut selection: StopSelection,
        cx: &mut Context<Self>,
    ) {
        let editor = self.editor.read(cx);
        if !selection.context.is_current(editor) {
            self.stop_selection = Some(StopSelection::new(editor));
            self.selection_drag = None;
            return;
        }
        let scroll = layer_scroll_base(&self.layer_scroll);
        let track_bounds = self.track_bounds();
        let origin = track_bounds.origin + scroll.offset();
        let bounds = bounds.intersect(&track_bounds);
        for row in self.rows.animations() {
            let address = &row.address;
            let Some(item) = editor.item(address.item_id()) else {
                continue;
            };
            let Some(track) = editor.animation_track(address) else {
                continue;
            };
            let clock = item.animation_clock(track, editor.frame_rate());
            for (index, stop) in track
                .stops()
                .iter()
                .enumerate()
                .skip(1)
                .take(track.stops().len().saturating_sub(2))
            {
                let position = origin
                    + point(
                        px(self.viewport.x_at_time(clock.key_time_at(stop.frame()))),
                        px((row.index as f32 + 0.5) * LAYER_HEIGHT),
                    );
                let hitbox =
                    Bounds::centered_at(position, size(px(STOP_HIT_WIDTH), px(LAYER_HEIGHT)));
                if bounds.intersects(&hitbox) {
                    selection.keys.insert((address.clone(), index));
                }
            }
        }
        self.stop_selection = Some(selection);
    }

    pub(crate) fn add_animation_stop(
        &mut self,
        address: &ScalarAddress,
        pattern_frame: Frame,
        playhead: Frame,
        source: StopValueSource,
        cx: &mut Context<Self>,
    ) {
        let stop = self.editor.update(cx, |editor, cx| {
            let stop = editor.insert_animation_stop(address, pattern_frame, source);
            if stop.is_some() {
                cx.notify();
            }
            stop
        });
        if let Some(stop) = stop {
            self.select_stop(address.clone(), stop, false, cx);
            self.transport
                .update(cx, |transport, cx| transport.set_playhead(playhead, cx));
        }
    }

    pub(crate) fn begin_stop_interaction(
        &mut self,
        address: ScalarAddress,
        stop: usize,
        event: &gpui::MouseDownEvent,
        cx: &mut Context<Self>,
    ) {
        self.edit_stops(cx);
        self.editor
            .update(cx, |editor, _| editor.finish_history_group());
        if !event.modifiers.shift && !self.edit_stops(cx).keys.contains(&(address.clone(), stop)) {
            self.select_stop(address, stop, false, cx);
        }
    }

    pub(super) fn begin_stop_drag(
        &mut self,
        address: ScalarAddress,
        stop: usize,
        cx: &mut Context<Self>,
    ) {
        let anchor = (address, stop);
        let selection = self.edit_stops(cx);
        selection.keys.insert(anchor.clone());
        let mut selected = vec![anchor.clone()];
        selected.extend(selection.keys.iter().filter(|key| **key != anchor).cloned());
        self.drag = StopDrag::begin(self.editor.read(cx), &selected).map(DragEdit::Stop);
    }

    pub(crate) fn select_stop(
        &mut self,
        address: ScalarAddress,
        stop: usize,
        additive: bool,
        cx: &mut Context<Self>,
    ) {
        let selection = self.edit_stops(cx);
        let key = (address, stop);
        if additive {
            if !selection.keys.remove(&key) {
                selection.keys.insert(key);
            }
        } else {
            selection.keys.clear();
            selection.keys.insert(key);
        }
        cx.notify();
    }

    pub(crate) fn open_animation_curve(
        &mut self,
        address: ScalarAddress,
        segment: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        self.edit_stops(cx);
        if let Some(segment) = segment {
            self.animation_selection.update(cx, |selection, cx| {
                selection.focus_segment(address, segment, &self.editor, cx);
            });
        } else {
            self.seek_to_item_if_outside(address.item_id(), cx);
            self.animation_selection
                .update(cx, |selection, cx| selection.select(address, cx));
        }
    }

    pub(crate) fn delete_selected_stops(&mut self, cx: &mut Context<Self>) {
        let Some(selection) = &self.stop_selection else {
            return;
        };
        if selection.context.is_current(self.editor.read(cx)) {
            let selected = selection.keys.iter().cloned().collect::<Vec<_>>();
            self.editor
                .update_if_changed(cx, |editor| editor.remove_animation_stops(&selected));
        }
        self.stop_selection = Some(StopSelection::new(self.editor.read(cx)));
        cx.notify();
    }

    pub(crate) fn edit_stops(&mut self, cx: &Context<Self>) -> &mut StopSelection {
        let editor = self.editor.read(cx);
        let selection = self
            .stop_selection
            .get_or_insert_with(|| StopSelection::new(editor));
        selection.validate(editor);
        selection
    }
}

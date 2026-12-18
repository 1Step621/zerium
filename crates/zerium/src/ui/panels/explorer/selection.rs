use std::{collections::HashSet, path::PathBuf};

use ::ui::ThemeColor;
use gpui::{
    Bounds, Context, Div, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Window, div,
    prelude::*,
};

use crate::ui::{components::selection::SelectionMarquee, panels::explorer::Explorer};

#[derive(Clone, Debug)]
pub(crate) struct ExplorerMarquee {
    geometry: SelectionMarquee,
    baseline: HashSet<PathBuf>,
}

impl Explorer {
    pub(crate) fn select_entry(
        &mut self,
        path: PathBuf,
        event: &MouseDownEvent,
        cx: &mut Context<Self>,
    ) {
        let additive = event.modifiers.shift || event.modifiers.control || event.modifiers.platform;
        if additive {
            if !self.selected_paths.insert(path.clone()) {
                self.selected_paths.remove(&path);
            }
        } else if !self.selected_paths.contains(&path) {
            self.selected_paths.clear();
            self.selected_paths.insert(path);
        }
        cx.notify();
        cx.stop_propagation();
    }

    pub(crate) fn begin_marquee(
        &mut self,
        event: &MouseDownEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let additive = event.modifiers.shift || event.modifiers.control || event.modifiers.platform;
        let baseline = if additive {
            self.selected_paths.clone()
        } else {
            self.selected_paths.clear();
            HashSet::new()
        };
        self.marquee = Some(ExplorerMarquee {
            geometry: SelectionMarquee::new(event.position),
            baseline,
        });
        cx.notify();
    }

    pub(crate) fn update_marquee(
        &mut self,
        event: &MouseMoveEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !event.dragging() {
            return;
        }
        let Some(marquee) = &mut self.marquee else {
            return;
        };
        marquee.geometry.update(event.position);
        if !marquee.geometry.is_active() {
            return;
        }
        let bounds = marquee.geometry.bounds();
        let baseline = marquee.baseline.clone();
        self.apply_marquee(bounds, baseline);
        cx.notify();
    }

    fn apply_marquee(&mut self, selection_bounds: Bounds<Pixels>, mut selected: HashSet<PathBuf>) {
        let viewport = self.scroll_handle.bounds();
        let scroll_offset = self.scroll_handle.offset();
        for (index, entry) in self.entries.iter().enumerate() {
            let Some(mut row) = self.scroll_handle.bounds_for_item(index) else {
                continue;
            };
            row.origin.x += scroll_offset.x;
            row.origin.y += scroll_offset.y;
            if row.intersects(&viewport) && row.intersects(&selection_bounds) {
                selected.insert(entry.path.clone());
            }
        }
        self.selected_paths = selected;
    }

    pub(crate) fn finish_marquee(&mut self, event: &MouseUpEvent, cx: &mut Context<Self>) {
        let Some(mut marquee) = self.marquee.take() else {
            return;
        };
        marquee.geometry.update(event.position);
        if marquee.geometry.is_active() {
            self.apply_marquee(marquee.geometry.bounds(), marquee.baseline);
        }
        cx.notify();
    }

    pub(crate) fn marquee_overlay(&self, colors: ThemeColor) -> Option<Div> {
        let marquee = self
            .marquee
            .as_ref()
            .filter(|marquee| marquee.geometry.is_active())?;
        let viewport = self.scroll_handle.bounds();
        let bounds = marquee.geometry.bounds().intersect(&viewport);
        if bounds.is_empty() {
            return None;
        }
        Some(
            div()
                .absolute()
                .left(bounds.origin.x - viewport.origin.x)
                .top(bounds.origin.y - viewport.origin.y)
                .w(bounds.size.width)
                .h(bounds.size.height)
                .border_1()
                .border_color(colors.primary)
                .bg(colors.primary.opacity(0.12)),
        )
    }
}

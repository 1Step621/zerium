//! Timeline pane composition and per-frame render state.
pub(crate) mod ruler;
pub(crate) use self::{
    item::{ItemFace, timeline_item},
    layer::{layer_row, timeline_track},
};
use crate::ui::components::MouseReleaseExt as _;
use crate::ui::{
    components::operation_hints::Hint,
    panels::timeline::{
        Timeline, TimelineRow, TimelineRows,
        dope_sheet::{StopKeys, animation_row},
        interaction::drop::DropTarget,
        timeline_grid,
        viewport::TimelineViewport,
    },
    workspace::ItemDrag,
};
mod capture;
mod item;
mod layer;
mod playhead;
mod selection;
mod time_range;

use std::{collections::HashSet, rc::Rc};

use ::ui::{
    ActiveTheme as _, IconName, Sizable as _, ThemeColor,
    button::{Button, ButtonVariants as _},
};
use gpui::{Context, Entity, MouseButton, Render, Window, div, prelude::*, px, uniform_list};
use rust_i18n::t;
use zerium_core::{
    project::{ItemId, LayerId, ScalarAddress, TimelineEditor},
    time::Frame,
};

use self::ruler::TimelineGrid;

#[derive(Clone)]
pub(crate) struct LayerRenderState {
    pub(crate) editor: Entity<TimelineEditor>,
    pub(crate) expanded_layers: Rc<HashSet<LayerId>>,
    pub(crate) selected_stops: Rc<StopKeys>,
    pub(crate) focused_animation: Option<(ScalarAddress, usize)>,
    pub(crate) context_menu_open: bool,
    pub(crate) stop_insertion: Option<(ScalarAddress, Frame)>,
    pub(crate) colors: ThemeColor,
    pub(crate) viewport: TimelineViewport,
    pub(crate) viewport_width: f32,
    detached_items: Rc<HashSet<ItemId>>,
    animated_layers: Rc<HashSet<LayerId>>,
    pub(crate) hidden_layers: Rc<HashSet<LayerId>>,
    pub(crate) drop_target: Option<DropTarget>,
    pub(crate) grid: TimelineGrid,
}

impl LayerRenderState {
    pub(crate) fn layer_background(&self, layer: usize) -> gpui::Hsla {
        if layer.is_multiple_of(2) {
            self.colors.background
        } else {
            self.colors.table_even
        }
    }
}

fn scroll_hints() -> [Hint; 2] {
    [
        Hint::gesture(
            rust_i18n::t!("hints.scroll").to_string(),
            rust_i18n::t!("hints.zoom_time").to_string(),
            gpui::Modifiers::control(),
        ),
        Hint::gesture(
            rust_i18n::t!("hints.scroll").to_string(),
            rust_i18n::t!("hints.scroll_layers").to_string(),
            gpui::Modifiers::alt(),
        ),
    ]
}

pub(super) fn navigation_hints() -> Vec<Hint> {
    let mut hints = vec![Hint::gesture(
        rust_i18n::t!("hints.right_drag").to_string(),
        rust_i18n::t!("hints.marquee_selection").to_string(),
        gpui::Modifiers::default(),
    )];
    hints.extend(scroll_hints());
    hints
}

impl Render for Timeline {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !cx.has_active_drag() {
            self.drop_target = None;
        }
        self.rebuild_rows(cx);
        let row_count = self.row_count(window, cx);
        let rows = self.rows.clone();
        let colors = cx.theme().colors;
        let viewport_width = self.track_viewport_width(window);
        let (frame_rate, playhead, animated_layers, hidden_layers, active_scene_is_empty) = {
            let editor = self.editor.read(cx);
            (
                editor.frame_rate(),
                editor.playhead(),
                Rc::new(
                    editor
                        .selected_items()
                        .filter_map(|(layer, item)| item.has_animation().then_some(layer))
                        .collect(),
                ),
                Rc::new(editor.hidden_layer_ids().clone()),
                editor.active_scene_id() != editor.main_scene_id()
                    && editor.active_scene().is_empty(),
            )
        };
        self.viewport.update_frame_rate(frame_rate);
        self.viewport.follow_playhead(playhead, viewport_width);
        let (ticks, grid) = timeline_grid(
            self.viewport,
            viewport_width,
            frame_rate,
            self.editor.read(cx).beat_guide(),
        );
        let ruler = self.ruler(colors, viewport_width, ticks, cx);
        let row_state = LayerRenderState {
            editor: self.editor.clone(),
            expanded_layers: Rc::new(self.expanded_layers.clone()),
            selected_stops: Rc::new(
                self.stop_selection
                    .as_ref()
                    .map(|selection| selection.keys.clone())
                    .unwrap_or_default(),
            ),
            focused_animation: {
                let selection = self.animation_selection.read(cx);
                selection
                    .address()
                    .cloned()
                    .zip(selection.focused_segment(self.editor.read(cx)))
            },
            context_menu_open: self.context_menu.is_some(),
            stop_insertion: self
                .context_menu
                .as_ref()
                .and_then(|menu| menu.stop_insertion.clone()),
            colors,
            viewport: self.viewport,
            viewport_width,
            animated_layers,
            detached_items: Rc::new(self.detached_items(cx).into_iter().collect()),
            hidden_layers,
            drop_target: self.drop_target,
            grid,
        };
        let capture_ranges = self.capture_ranges(colors, cx);
        let stretch_overlay = self.stretch_overlay(colors, viewport_width, cx);
        let playhead_overlay = playhead::playhead_overlay(
            self.viewport.x_at_frame(playhead),
            viewport_width,
            colors.primary,
        );
        let timeline = cx.entity();
        let timeline_for_geometry = timeline.clone();
        let file_drop_error = self.file_drop_error.clone();
        let focus_handle = self.focus_handle.clone();

        div()
            .on_frame(move |geometry: gpui::ElementGeometry, _, cx| {
                timeline_for_geometry.update(cx, |this, cx| {
                    this.fit_initial_viewport(f32::from(geometry.bounds.size.width), cx);
                });
            })
            .id("timeline-root")
            .relative()
            .track_focus(&self.focus_handle)
            .on_modifiers_changed(cx.listener(|this, _, window, cx| {
                this.refresh_drag(window, cx);
                cx.notify();
            }))
            .capture_any_mouse_down(move |_, window, cx| {
                focus_handle.focus(window, cx);
            })
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .on_mouse_move(
                cx.listener(|this, event: &gpui::MouseMoveEvent, window, cx| {
                    if event.pressed_button != Some(MouseButton::Left) && this.drag.is_some() {
                        this.finish_pointer_drag(cx);
                    }
                    if ItemDrag::from_timeline(cx) {
                        this.update_drag(event.position, event.modifiers, window, cx);
                    }
                    this.update_playhead_scrub(event, window, cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::app::actions::DeleteSelectedItem, _, cx| {
                    if this.stop_selection.is_none() {
                        cx.propagate();
                    } else {
                        this.delete_selected_stops(cx);
                    }
                }),
            )
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.key != "escape" {
                    return;
                }
                if this.clear_time_selection() {
                    cx.notify();
                    cx.stop_propagation();
                } else if let Some(selection) = &mut this.stop_selection
                    && !selection.keys.is_empty()
                {
                    selection.keys.clear();
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .on_click(cx.listener(Self::clear_selection_on_double_click))
            .on_left_release(cx, Self::release_pointer_drag)
            .on_drag_move(cx.listener(Self::drag_moved))
            .bg(colors.background)
            .text_color(colors.foreground)
            .child(ruler)
            .child(
                uniform_list(
                    "timeline-layers",
                    row_count,
                    move |visible_range, _window, cx| {
                        timeline.update(cx, |_, cx| {
                            visible_range
                                .map(|index| render_row(index, &rows, &row_state, cx))
                                .collect::<Vec<_>>()
                        })
                    },
                )
                .track_scroll(&self.layer_scroll)
                .flex_1()
                .min_h_0()
                .w_full(),
            )
            .when_some(capture_ranges, |this, ranges| this.child(ranges))
            .when_some(stretch_overlay, |this, marker| this.child(marker))
            .child(self.selection_overlay(colors, cx))
            .when_some(playhead_overlay, |this, playhead| this.child(playhead))
            .when_some(
                self.context_menu_overlay(colors, cx.entity()),
                |this, menu| this.child(menu),
            )
            .when(active_scene_is_empty, |this| {
                this.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .items_center()
                                .gap_3()
                                .px_5()
                                .py_4()
                                .rounded_md()
                                .border_1()
                                .border_color(colors.border)
                                .bg(colors.background.opacity(0.96))
                                .shadow_md()
                                .text_sm()
                                .child(t!("timeline.empty_scene").to_string())
                                .child(
                                    Button::new("timeline-delete-empty-scene")
                                        .small()
                                        .danger()
                                        .icon(IconName::Delete)
                                        .label(t!("timeline.delete_scene").to_string())
                                        .tooltip(t!("timeline.delete_scene_tooltip").to_string())
                                        .on_click(cx.listener(Self::delete_empty_scene)),
                                ),
                        ),
                )
            })
            .when_some(file_drop_error, |this, error| {
                this.child(
                    div()
                        .absolute()
                        .left(px(8.))
                        .bottom(px(8.))
                        .max_w(px(520.))
                        .px_2()
                        .py_1()
                        .rounded_sm()
                        .border_1()
                        .border_color(colors.danger)
                        .bg(colors.background.opacity(0.96))
                        .text_sm()
                        .text_color(colors.danger)
                        .child(error),
                )
            })
    }
}

fn render_row(
    row_index: usize,
    rows: &TimelineRows,
    state: &LayerRenderState,
    cx: &mut Context<Timeline>,
) -> gpui::AnyElement {
    let layer_index = match rows.row(row_index) {
        TimelineRow::Property(row) => {
            let last_in_layer = rows.row(row_index + 1).layer() != row.layer;
            return animation_row(row, last_in_layer, state, cx);
        }
        TimelineRow::Layer(layer) => layer.get() as usize,
    };
    layer_row(layer_index, state, cx).into_any_element()
}

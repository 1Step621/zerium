use std::rc::Rc;

use ::ui::{
    Icon, IconName, Sizable as _, ThemeColor,
    button::{Button, ButtonVariants as _},
};
use gpui::{
    Bounds, Context, Div, Hsla, MouseButton, PathBuilder, Pixels, Window, canvas, div, point,
    prelude::*, px,
};
use rust_i18n::t;
use zerium_core::{project::BeatGuide, time::FrameRate};

use crate::{
    app::transport::TransportMode,
    ui::{
        components::{
            input::choice::choice_menu,
            operation_hints::{Hint, OperationHintExt as _},
            pane::PANE_HEADER_HEIGHT,
        },
        panels::timeline::{LAYER_HEADER_WIDTH, Timeline, time_grid, viewport::TimelineViewport},
    },
};

#[derive(Clone)]
pub(crate) struct TimelineGrid {
    pub(crate) ruler_ticks: Rc<Vec<(String, f32)>>,
    pub(crate) beat_ticks: Rc<Vec<f32>>,
    pub(crate) frame_ticks: Rc<Vec<f32>>,
}

const SCENE_SWITCHER_LABEL_WIDTH: usize = 12;

impl Timeline {
    pub(crate) fn ruler(
        &self,
        colors: ThemeColor,
        viewport_width: f32,
        ruler_ticks: Rc<Vec<(String, f32)>>,
        cx: &mut Context<Self>,
    ) -> Div {
        let (active_scene_name, scenes, active_scene_id, can_select) = {
            let editor = self.editor.read(cx);
            (
                editor.active_scene().name().to_owned(),
                editor
                    .scenes()
                    .into_iter()
                    .map(|scene| (scene.id(), scene.name().to_owned()))
                    .collect::<Vec<_>>(),
                editor.active_scene_id(),
                Self::time_selection_limit(editor).is_some(),
            )
        };
        let select_hint = can_select.then(|| {
            Hint::gesture(
                t!("hints.right_drag").to_string(),
                t!("hints.select_time").to_string(),
                gpui::Modifiers::default(),
            )
        });
        let ruler_ticks = ruler_ticks.as_ref().clone();
        let mut label_width = 0;
        let active_scene_label = active_scene_name
            .char_indices()
            .find_map(|(index, character)| {
                label_width += if character.is_ascii() { 1 } else { 2 };
                (label_width > SCENE_SWITCHER_LABEL_WIDTH - 2)
                    .then(|| format!("{}…", &active_scene_name[..index]))
            })
            .unwrap_or_else(|| active_scene_name.clone());
        let (playback_icon, playback_tooltip) =
            if let TransportMode::Playing(_) = self.transport.read(cx).mode() {
                (IconName::Pause, t!("timeline.stop").to_string())
            } else {
                (IconName::Play, t!("timeline.play").to_string())
            };

        div()
            .h(px(PANE_HEADER_HEIGHT))
            .flex_none()
            .flex()
            .border_b_1()
            .border_color(colors.border)
            .bg(colors.background)
            .child(
                div()
                    .w(px(LAYER_HEADER_WIDTH))
                    .h_full()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_1()
                    .px_1()
                    .border_r_1()
                    .border_color(colors.border)
                    .bg(colors.title_bar)
                    .on_scroll_wheel(cx.listener(Self::on_label_scroll))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(
                                transport_button(
                                    "timeline-previous",
                                    Icon::new(IconName::ChevronLeft),
                                    t!("timeline.previous_frame").to_string(),
                                )
                                .on_click(cx.listener(Self::previous_frame)),
                            )
                            .child(
                                transport_button(
                                    "timeline-play",
                                    Icon::new(playback_icon),
                                    playback_tooltip,
                                )
                                .on_click(cx.listener(Self::toggle_playback_button)),
                            )
                            .child(
                                transport_button(
                                    "timeline-next",
                                    Icon::new(IconName::ChevronRight),
                                    t!("timeline.next_frame").to_string(),
                                )
                                .on_click(cx.listener(Self::next_frame)),
                            ),
                    )
                    .child(choice_menu(
                        Button::new("timeline-scene-switcher")
                            .ghost()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .label(active_scene_label)
                            .tooltip(active_scene_name),
                        Some(active_scene_id),
                        scenes,
                        cx.listener(|timeline, id: &zerium_core::project::SceneId, _, cx| {
                            timeline.switch_scene(*id, cx)
                        }),
                    )),
            )
            .child(
                div()
                    .id("timeline-ruler-track")
                    .relative()
                    .flex_1()
                    .h_full()
                    .overflow_hidden()
                    .on_mouse_down(MouseButton::Left, cx.listener(Self::begin_playhead_scrub))
                    .when(can_select, |track| {
                        track.on_mouse_down(
                            MouseButton::Right,
                            cx.listener(|this, event, window, cx| {
                                this.begin_time_selection(None, event, window, cx);
                            }),
                        )
                    })
                    .on_scroll_wheel(cx.listener(Self::on_track_scroll))
                    .child(
                        div()
                            .absolute()
                            .size_full()
                            .children(ruler_ticks.into_iter().map(|(label, tick_x)| {
                                div()
                                    .absolute()
                                    .top_0()
                                    .bottom_0()
                                    .left(px(tick_x))
                                    .border_l_1()
                                    .border_color(colors.border)
                                    .flex()
                                    .items_center()
                                    .pl_1()
                                    .text_sm()
                                    .text_color(colors.muted_foreground)
                                    .child(label)
                            })),
                    )
                    .when_some(
                        self.stretch_marker(colors, viewport_width, cx),
                        |this, marker| this.child(marker),
                    )
                    .when_some(
                        self.range_marker(colors.primary, viewport_width, cx),
                        |track, marker| track.child(marker),
                    )
                    .operation_hints(select_hint.into_iter().chain(super::scroll_hints())),
            )
    }
}

fn transport_button(id: &'static str, icon: Icon, tooltip: String) -> Button {
    Button::new(id)
        .icon(icon)
        .tooltip(tooltip)
        .small()
        .compact()
        .ghost()
}

pub(crate) fn timeline_grid(
    viewport: TimelineViewport,
    viewport_width: f32,
    frame_rate: FrameRate,
    beat_guide: BeatGuide,
) -> TimelineGrid {
    let (start, end) = viewport.visible_time_range(viewport_width);
    let pixels_per_second = viewport.pixels_per_second();
    let positions = |grid: time_grid::Grid| {
        grid.visible_times(start, end)
            .map(|frame| viewport.x_at_time(frame))
            .collect()
    };
    let ruler_ticks = time_grid::Grid::ruler(pixels_per_second)
        .visible_times(start, end)
        .map(|frame| {
            (
                time_grid::format_timestamp(frame),
                viewport.x_at_time(frame),
            )
        })
        .collect();
    TimelineGrid {
        ruler_ticks: Rc::new(ruler_ticks),
        beat_ticks: Rc::new(positions(time_grid::Grid::beats(
            pixels_per_second,
            beat_guide,
            frame_rate,
        ))),
        frame_ticks: Rc::new(positions(time_grid::Grid::frames(
            pixels_per_second,
            frame_rate,
        ))),
    }
}

fn paint_vertical_lines(
    bounds: Bounds<Pixels>,
    positions: impl IntoIterator<Item = f32>,
    color: Hsla,
    window: &mut Window,
) {
    let scale = window.scale_factor();
    let pixel = px(1. / scale);
    let mut builder = PathBuilder::stroke(pixel);
    for tick_x in positions {
        if tick_x < -1. || tick_x > f32::from(bounds.size.width) + 1. {
            continue;
        }
        let x = px(((f32::from(bounds.origin.x) + tick_x) * scale).floor() / scale) + pixel * 0.5;
        builder.move_to(point(x, bounds.origin.y));
        builder.line_to(point(x, bounds.origin.y + bounds.size.height));
    }
    if let Ok(path) = builder.build() {
        window.paint_path(path, color);
    }
}

pub(crate) fn grid_canvas(
    grid: TimelineGrid,
    color_major: Hsla,
    color_minor: Hsla,
) -> impl IntoElement {
    canvas(
        move |_, _, _| grid,
        move |bounds, grid, window, _| {
            paint_vertical_lines(
                bounds,
                grid.frame_ticks.iter().copied(),
                color_minor,
                window,
            );
            paint_vertical_lines(bounds, grid.beat_ticks.iter().copied(), color_major, window);
        },
    )
    .absolute()
    .size_full()
}

use crate::ui::{
    components::{
        animation::animation_stop_marker,
        operation_hints::{Hint, OperationHintExt as _},
    },
    panels::animation_curve::*,
};

impl AnimationCurveEditor {
    pub(super) fn render_overview(
        &self,
        selected: Rc<SelectedCurve>,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let colors = cx.theme().colors;
        let curve_color = colors.primary;
        let curve_editor = cx.entity();
        let interaction_geometry = self.graph_geometry();
        let source_segment = selected.source_segment;
        let source_stop_count = selected.source_stop_frames.len();
        let overview_playhead_progress = selected.source_playhead_progress;
        let overview_stops = selected.stop_positions();
        let dragging_stop = match &self.graph_interaction {
            GraphInteraction::StopDrag { stop, .. } => Some(*stop),
            _ => None,
        };
        let beat_guide = self.editor.read(cx).beat_guide();
        let overview_context_menu_editor = curve_editor.clone();
        let overview_start = selected.clock.start_time();
        let overview_duration = selected.clock.span();
        let overview_pixels_per_second = self.graph_pixels_per_second(overview_duration);
        let mut overview_ticks = [
            time_grid::Grid::frames(overview_pixels_per_second, selected.frame_rate),
            time_grid::Grid::beats(overview_pixels_per_second, beat_guide, selected.frame_rate),
        ]
        .into_iter()
        .flat_map(|grid| grid.visible_times(overview_start, overview_start + overview_duration))
        .map(|frame| ((frame - overview_start) / overview_duration) as f32)
        .filter(|progress| (0. ..=1.).contains(progress))
        .collect::<Vec<_>>();
        overview_ticks.sort_unstable_by(f32::total_cmp);
        overview_ticks.dedup();
        div()
            .w_full()
            .h(px(12.))
            .flex_none()
            .pl(px(Self::GRAPH_INSET_LEFT))
            .pr(px(Self::GRAPH_INSET_RIGHT))
            .child(
                div()
                    .id("animation-segment-overview-bar")
                    .relative()
                    .size_full()
                    .child(
                        div()
                            .absolute()
                            .top(px(3.))
                            .h(px(6.))
                            .w_full()
                            .overflow_hidden()
                            .rounded_sm()
                            .bg(colors.border.opacity(0.45))
                            .children({
                                let overview_editor = curve_editor.clone();
                                let view = selected.clone();
                                let geometry = interaction_geometry;
                                overview_stops.windows(2).enumerate().filter_map(
                                    move |(segment, stops)| {
                                        let geometry = geometry?;
                                        let view = view.clone();
                                        let start = stops[0].clamp(0., 1.);
                                        let width = (stops[1] - start).clamp(0., 1.);
                                        let segment_editor = overview_editor.clone();
                                        let fill = if segment == source_segment {
                                            curve_color
                                        } else {
                                            colors.secondary
                                        };
                                        Some(
                                            div()
                                                .id(("animation-segment-overview", segment))
                                                .absolute()
                                                .left(relative(start))
                                                .top_0()
                                                .bottom_0()
                                                .w(relative(width))
                                                .border_r_1()
                                                .border_color(colors.background)
                                                .bg(fill)
                                                .hover(move |style| style.bg(fill.lighten(0.12)))
                                                .active(move |style| style.bg(fill.darken(0.12)))
                                                .cursor_pointer()
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    move |event, _, cx| {
                                                        cx.stop_propagation();
                                                        segment_editor.update(cx, |editor, cx| {
                                                            editor.focus_source_segment(
                                                                &view,
                                                                geometry,
                                                                segment,
                                                                event.position,
                                                                cx,
                                                            );
                                                        });
                                                    },
                                                ),
                                        )
                                    },
                                )
                            })
                            .children(overview_ticks.into_iter().map(|progress| {
                                div()
                                    .absolute()
                                    .left(relative(progress))
                                    .top_0()
                                    .bottom_0()
                                    .w(px(1.))
                                    .bg(colors.foreground.opacity(0.45))
                            })),
                    )
                    .child(
                        div()
                            .absolute()
                            .left(relative(overview_playhead_progress.clamp(0., 1.)))
                            .top_0()
                            .bottom_0()
                            .ml(px(-1.))
                            .w(px(2.))
                            .bg(colors.foreground),
                    )
                    .children(overview_stops.into_iter().enumerate().filter_map({
                        let geometry = interaction_geometry
                            .filter(|geometry| geometry.plot.size.width > px(0.));
                        move |(stop, position)| {
                            let geometry = geometry?;
                            (stop > 0 && stop + 1 < source_stop_count).then(|| {
                                let drag_view = selected.clone();
                                let start_editor = curve_editor.clone();
                                let color = colors.primary;
                                div()
                                    .id(("animation-stop-overview", stop))
                                    .absolute()
                                    .left(relative(position.clamp(0., 1.)))
                                    .top_0()
                                    .bottom_0()
                                    .ml(px(-Self::OVERVIEW_STOP_HANDLE_WIDTH * 0.5))
                                    .w(px(Self::OVERVIEW_STOP_HANDLE_WIDTH))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded_sm()
                                    .cursor(gpui::CursorStyle::ResizeLeftRight)
                                    .when(dragging_stop == Some(stop), |style| {
                                        style.bg(color.opacity(0.12))
                                    })
                                    .hover(move |style| style.bg(color.opacity(0.18)))
                                    .active(move |style| style.bg(color.opacity(0.28)))
                                    .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                        cx.stop_propagation();
                                        start_editor.update(cx, |editor, cx| {
                                            editor
                                                .prepare_stop_drag(stop, &drag_view, geometry, cx);
                                        });
                                    })
                                    .on_click(|_, _, cx| cx.stop_propagation())
                                    .on_drag(CurveDrag, move |drag, _, _, cx| {
                                        cx.stop_propagation();
                                        cx.new(|_| drag.clone())
                                    })
                                    .child(animation_stop_marker(
                                        false,
                                        dragging_stop == Some(stop),
                                        colors,
                                    ))
                                    .operation_hints([Hint::gesture(
                                        rust_i18n::t!("hints.drag").to_string(),
                                        rust_i18n::t!("hints.independent_stop").to_string(),
                                        gpui::Modifiers::alt(),
                                    )])
                            })
                        }
                    }))
                    .context_menu(move |menu, window, cx| {
                        let position = window.mouse_position();
                        Self::overview_menu(
                            &overview_context_menu_editor,
                            menu,
                            position,
                            window,
                            cx,
                        )
                    }),
            )
    }
}

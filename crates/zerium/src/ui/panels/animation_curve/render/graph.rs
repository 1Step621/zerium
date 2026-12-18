use super::{format_number, graph_canvas};
use crate::ui::{
    components::{
        animation::animation_stop_marker,
        operation_hints::{Hint, OperationHintExt as _},
    },
    panels::animation_curve::*,
};

impl AnimationCurveEditor {
    pub(super) fn render_graph(
        &self,
        selected: &Rc<SelectedCurve>,
        controls: impl IntoElement,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let colors = cx.theme().colors;
        let curve = selected.curve;
        let playhead_progress = selected.playhead_progress;
        let curve_editor = cx.entity();
        let stops = curve.endpoints;
        let source_segment = selected.source_segment;
        let source_stop_count = selected.source_stop_frames.len();
        let dragging_stop = match &self.graph_interaction {
            GraphInteraction::StopDrag { stop, .. } => Some(*stop),
            _ => None,
        };
        let playhead_position = [playhead_progress, curve.evaluate(playhead_progress)];
        let axis_suffix = selected.axis_suffix.clone();
        let beat_guide = self.editor.read(cx).beat_guide();
        let curve_grid = self.time_grid(selected, beat_guide);
        let value_ticks = curve_grid.values.clone();
        let time_ticks = curve_grid.ruler_ticks.clone();
        let stop_nodes = stops
            .iter()
            .enumerate()
            .filter_map(|(index, stop)| {
                let (screen, margin_left, margin_bottom) = point_layout(*stop, 7.);
                let source_stop = source_segment + index;
                let fixed = source_stop == 0 || source_stop + 1 == source_stop_count;
                screen_position_is_visible(screen).then(|| {
                    div()
                        .id(("animation-stop", index))
                        .absolute()
                        .left(relative(screen[0]))
                        .bottom(relative(screen[1]))
                        .ml(px(margin_left))
                        .mb(px(margin_bottom))
                        .size(px(14.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(!fixed, |stop| {
                            stop.cursor(gpui::CursorStyle::ResizeLeftRight)
                        })
                        .child(animation_stop_marker(
                            fixed,
                            dragging_stop == Some(source_stop),
                            colors,
                        ))
                })
            })
            .collect::<Vec<_>>();
        let graph = div()
            .id("animation-curve-graph")
            .relative()
            .w_full()
            .flex_1()
            .min_h_0()
            .bg(colors.background)
            .overflow_hidden()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|editor, event: &gpui::MouseDownEvent, _, cx| {
                    editor.graph_press_started(event.position, cx);
                    cx.stop_propagation();
                }),
            )
            .on_mouse_move(cx.listener(|editor, event, _, cx| {
                editor.graph_press_moved(event, cx);
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|editor, _, _, cx| {
                    editor.end_graph_press(cx);
                }),
            )
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(graph_canvas(
                curve,
                playhead_progress,
                curve_grid,
                curve_editor.clone(),
            ))
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .w(px(Self::GRAPH_INSET_LEFT - 2.))
                    .bg(colors.background),
            )
            .children(value_ticks.into_iter().map(move |(value, screen_y)| {
                let label = format!("{}{}", format_number(value), axis_suffix);
                div()
                    .absolute()
                    .left(px(4.))
                    .bottom(relative(screen_y))
                    .mb(px(Self::GRAPH_INSET_BOTTOM * (1. - screen_y)
                        - Self::GRAPH_INSET_TOP * screen_y
                        - 7.))
                    .w(px(Self::GRAPH_INSET_LEFT - 10.))
                    .text_right()
                    .text_xs()
                    .text_color(colors.muted_foreground)
                    .child(label)
            }))
            .children(time_ticks.into_iter().map(move |(label, screen_x)| {
                div()
                    .absolute()
                    .left(relative(screen_x))
                    .bottom(px(1.))
                    .ml(px(Self::GRAPH_INSET_LEFT * (1. - screen_x)
                        - Self::GRAPH_INSET_RIGHT * screen_x
                        - 32.))
                    .w(px(64.))
                    .text_center()
                    .text_xs()
                    .text_color(colors.muted_foreground)
                    .child(label)
            }))
            .children(stop_nodes)
            .when(screen_position_is_visible(playhead_position), |this| {
                this.child(
                    div()
                        .absolute()
                        .left(relative(playhead_position[0]))
                        .bottom(relative(playhead_position[1]))
                        .ml(px(Self::GRAPH_INSET_LEFT * (1. - playhead_position[0])
                            - Self::GRAPH_INSET_RIGHT * playhead_position[0]
                            - 4.))
                        .mb(px(Self::GRAPH_INSET_BOTTOM * (1. - playhead_position[1])
                            - Self::GRAPH_INSET_TOP * playhead_position[1]
                            - 4.))
                        .size(px(8.))
                        .rounded_full()
                        .border_1()
                        .border_color(colors.background)
                        .bg(colors.primary),
                )
            })
            .children(
                [BezierHandle::Out, BezierHandle::In]
                    .into_iter()
                    .filter_map(|handle| self.render_handle(selected, handle, cx)),
            );

        let graph = graph.context_menu(move |menu, window, cx| {
            let position = window.mouse_position();
            Self::graph_menu(&curve_editor, menu, position, window, cx)
        });
        graph.child(controls).into_any_element()
    }

    fn render_handle(
        &self,
        selected: &Rc<SelectedCurve>,
        handle: BezierHandle,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let geometry = self.graph_geometry()?;
        let colors = cx.theme().colors;
        let curve_color = colors.primary;
        let curve_editor = cx.entity();
        let curve = &selected.curve;
        let active_handle = match &self.graph_interaction {
            GraphInteraction::HandleDrag { handle, .. } => Some(*handle),
            _ => None,
        };
        let position = curve.handle_position(handle)?;
        let visible = screen_position_is_visible(position);
        let display = curve.handle_display_position(handle)?;
        let radius = if visible { 5. } else { 8. };
        let (screen, margin_left, margin_bottom) = point_layout(display, radius);
        let id = match handle {
            BezierHandle::In => "animation-handle-in",
            BezierHandle::Out => "animation-handle-out",
        };
        let select_editor = curve_editor.clone();
        let reveal_editor = curve_editor;
        let drag_view = selected.clone();
        Some(
            div()
                .id(id)
                .absolute()
                .left(relative(screen[0]))
                .bottom(relative(screen[1]))
                .ml(px(margin_left))
                .mb(px(margin_bottom))
                .size(px(radius * 2.))
                .bg(colors.background)
                .cursor_pointer()
                .when(visible, |node| {
                    node.rounded_full()
                        .border_2()
                        .border_color(if active_handle == Some(handle) {
                            curve_color
                        } else {
                            curve_color.opacity(0.75)
                        })
                        .on_drag(CurveDrag, move |drag, _, _, cx| {
                            cx.stop_propagation();
                            cx.new(|_| drag.clone())
                        })
                })
                .when(!visible, |node| {
                    node.text_color(curve_color).child(
                        Icon::new(if position[1] > 1. {
                            IconName::ChevronUp
                        } else {
                            IconName::ChevronDown
                        })
                        .small(),
                    )
                })
                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    cx.stop_propagation();
                    if visible {
                        select_editor.update(cx, |editor, cx| {
                            editor.prepare_handle_drag(handle, drag_view.clone(), geometry, cx);
                        });
                    }
                })
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    if !visible {
                        reveal_editor.update(cx, |editor, cx| editor.fit_value_view(true, cx));
                    }
                })
                .operation_hints(if visible {
                    vec![Hint::gesture(
                        rust_i18n::t!("hints.drag").to_string(),
                        rust_i18n::t!("hints.independent_curve").to_string(),
                        gpui::Modifiers::alt(),
                    )]
                } else {
                    Vec::new()
                })
                .into_any_element(),
        )
    }
}

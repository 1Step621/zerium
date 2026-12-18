mod canvas;
mod controls;
mod curve;
mod graph;
mod grid;
mod overview;
use rust_i18n::t;

use self::{canvas::graph_canvas, curve::format_number, grid::normalized_value};
use crate::ui::components::MouseReleaseExt as _;
use crate::ui::panels::animation_curve::*;

struct CurveGrid {
    ruler_ticks: Vec<(String, f32)>,
    beat_ticks: Vec<f32>,
    frame_ticks: Vec<f32>,
    values: Vec<(f64, f32)>,
}

impl Render for AnimationCurveEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors;
        let Some(selected) = self.selected_curve(cx) else {
            self.handle_fit_target = None;
            self.number_edit = None;
            return div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(colors.background)
                .text_sm()
                .text_color(colors.muted_foreground)
                .child(t!("curve.select_property").to_string())
                .into_any_element();
        };
        self.handle_fit_target =
            if let SegmentInterpolation::Custom(_) = selected.curve.interpolation {
                self.handle_fit_target
                    .take()
                    .filter(|target| target.matches(&selected))
            } else {
                None
            };
        let mut title = format!(
            "{} · {}",
            selected.label,
            t!(
                "curve.segment",
                current = selected.source_segment + 1,
                total = selected.source_stop_frames.len().saturating_sub(1)
            )
        );
        let dragged_frame = match self.graph_interaction {
            GraphInteraction::StopDrag { stop, .. } => selected.source_stop_frames.get(stop),
            _ => None,
        };
        if let Some(frame) = dragged_frame {
            let time = selected.clock.key_time_at(*frame);
            title.push_str(&format!(
                " · {}",
                t!(
                    "curve.frame_time",
                    frame = format_number(time.frames(selected.frame_rate)),
                    seconds = format_number(time.get())
                )
            ));
        }
        let repeat_controls = self.repeat_controls(&selected, cx);
        // Render and pointer handlers share the same resolved curve. Drag starts
        // keep this snapshot so a repaint cannot change their coordinate system.
        let selected = Rc::new(selected);
        let controls = self.render_graph_controls(&selected, cx);
        let graph = self.render_graph(&selected, controls, cx);
        let segment_overview = self.render_overview(selected, cx);
        let focus_handle = self.focus_handle.clone();

        div()
            .track_focus(&self.focus_handle)
            .capture_any_mouse_down(move |_, window, cx| {
                focus_handle.focus(window, cx);
            })
            .size_full()
            .flex()
            .flex_col()
            .bg(colors.background)
            .on_drag_move(cx.listener(Self::move_number))
            .on_drag_move(
                cx.listener(|editor, event: &gpui::DragMoveEvent<CurveDrag>, _, cx| {
                    if event.event.pressed_button != Some(MouseButton::Left) {
                        editor.end_pointer_drag(cx);
                        return;
                    }
                    let position = event.event.position;
                    match editor.graph_interaction {
                        GraphInteraction::HandleDrag { .. } => editor.move_handle(position, cx),
                        GraphInteraction::StopDrag { .. } => editor.move_stop_from_overview(
                            f32::from(position.x),
                            event.event.modifiers.alt,
                            cx,
                        ),
                        _ => {}
                    }
                }),
            )
            .on_left_release(cx, |editor, cx| {
                editor.end_graph_press(cx);
                editor.end_pointer_drag(cx);
            })
            .child(
                pane_header(colors)
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(title),
                    )
                    .child(repeat_controls),
            )
            .child(
                div()
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .p_3()
                    .gap_2()
                    .child(segment_overview)
                    .child(graph),
            )
            .into_any_element()
    }
}

use crate::{app::transport::TransportMode, ui::panels::animation_curve::*};

impl AnimationCurveEditor {
    pub(super) fn graph_stop_at_position(
        &self,
        position: gpui::Point<Pixels>,
        selected: &SelectedCurve,
    ) -> Option<usize> {
        const HIT_RADIUS: f32 = 10.;
        let geometry = self.graph_geometry()?;
        selected
            .curve
            .endpoints
            .iter()
            .enumerate()
            .find_map(|(index, stop)| {
                let distance = position - geometry.position(*stop);
                (distance.magnitude() <= f64::from(HIT_RADIUS))
                    .then_some(selected.source_segment + index)
            })
    }

    pub(super) fn overview_stop_at_position(
        &self,
        position: gpui::Point<Pixels>,
        selected: &SelectedCurve,
    ) -> Option<usize> {
        let geometry = self.graph_geometry()?;
        if geometry.plot.size.width <= px(0.) {
            return None;
        }
        let pointer_x = f32::from(position.x);
        selected
            .stop_positions()
            .into_iter()
            .enumerate()
            .map(|(index, progress)| {
                let stop_x = f32::from(geometry.position([progress.clamp(0., 1.), 0.]).x);
                (index, (pointer_x - stop_x).abs())
            })
            .filter(|(_, distance)| *distance <= Self::OVERVIEW_STOP_HANDLE_WIDTH * 0.5)
            .min_by(|left, right| left.1.total_cmp(&right.1))
            .map(|(index, _)| index)
    }

    fn graph_screen_position(&self, position: gpui::Point<Pixels>) -> Option<[f32; 2]> {
        Some(self.graph_geometry()?.normalized(position))
    }

    pub(in crate::ui::panels::animation_curve) fn focus_source_segment(
        &mut self,
        selected: &SelectedCurve,
        geometry: GraphGeometry,
        segment: usize,
        position: gpui::Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let screen = geometry.normalized(position);
        let Some(frame) =
            selected.frame_at_pattern_frame(selected.clock.frame_at_progress(f64::from(screen[0])))
        else {
            return;
        };
        self.selection.update(cx, |selection, cx| {
            selection.focus_segment(selected.address.clone(), segment, &self.editor, cx);
        });
        self.transport
            .update(cx, |transport, cx| transport.set_playhead(frame, cx));
    }

    /// Seek on press; while playing, suspend playback until release.
    pub(in crate::ui::panels::animation_curve) fn graph_press_started(
        &mut self,
        position: gpui::Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.end_pointer_drag(cx);
        let in_plot = self
            .graph_screen_position(position)
            .is_some_and(|screen| (0. ..=1.).contains(&screen[0]));
        if !in_plot {
            self.graph_interaction = GraphInteraction::Idle;
            return;
        }
        self.graph_interaction = GraphInteraction::Background {
            origin: position,
            dragged: false,
        };
        if let TransportMode::Playing(_) = self.transport.read(cx).mode() {
            self.transport.update(cx, |transport, cx| {
                transport.begin_scrub(ScrubSource::AnimationCurve, cx);
            });
        }
        if let Some(frame) = self.frame_at_graph_position(position, cx) {
            self.transport
                .update(cx, |transport, cx| transport.set_playhead(frame, cx));
        }
    }

    /// Promote a press to a scrub after the drag threshold, then follow the pointer.
    pub(in crate::ui::panels::animation_curve) fn graph_press_moved(
        &mut self,
        event: &gpui::MouseMoveEvent,
        cx: &mut Context<Self>,
    ) {
        // Mouse-up can be lost outside the window. A hover must never continue
        // or promote a stale press into a scrub when the pointer returns.
        if event.pressed_button != Some(MouseButton::Left) {
            self.end_pointer_drag(cx);
            self.end_graph_press(cx);
            return;
        }
        let GraphInteraction::Background { origin, dragged } = self.graph_interaction else {
            return;
        };
        let position = event.position;
        let delta = [
            f32::from(position.x - origin.x),
            f32::from(position.y - origin.y),
        ];
        let crossed_threshold =
            !dragged && delta[0].hypot(delta[1]) >= Self::PRESS_DRAG_THRESHOLD_PX;
        if crossed_threshold {
            self.graph_interaction = GraphInteraction::Background {
                origin,
                dragged: true,
            };
            self.transport.update(cx, |transport, cx| {
                if let TransportMode::Scrubbing(ScrubSource::AnimationCurve) = transport.mode() {
                    return;
                }
                transport.begin_scrub(ScrubSource::AnimationCurve, cx);
            });
        }
        if let TransportMode::Scrubbing(ScrubSource::AnimationCurve) =
            self.transport.read(cx).mode()
        {
            self.seek_playhead_from_graph(position, cx);
        }
    }

    pub(in crate::ui::panels::animation_curve) fn end_graph_press(
        &mut self,
        cx: &mut Context<Self>,
    ) {
        if let GraphInteraction::Background { .. } = self.graph_interaction {
            self.graph_interaction = GraphInteraction::Idle;
        }
        self.finish_playhead_scrub(cx);
    }

    fn frame_at_graph_position(&self, position: gpui::Point<Pixels>, cx: &App) -> Option<Frame> {
        let screen = self.graph_screen_position(position)?;
        let progress = screen[0].clamp(0., 1.);
        let selected = self.selected_curve(cx)?;
        selected.frame_at_pattern_frame(selected.segment_frame_at_progress(progress))
    }

    pub(super) fn pattern_frame_at_graph_position(
        &self,
        position: gpui::Point<Pixels>,
        selected: &SelectedCurve,
    ) -> Option<Frame> {
        let progress = self.graph_screen_position(position)?[0].clamp(0., 1.);
        Some(selected.segment_frame_at_progress(progress))
    }

    pub(super) fn pattern_frame_at_overview_position(
        &self,
        position: gpui::Point<Pixels>,
        selected: &SelectedCurve,
    ) -> Option<Frame> {
        let progress = self.graph_screen_position(position)?[0].clamp(0., 1.);
        Some(selected.clock.frame_at_progress(f64::from(progress)))
    }

    fn seek_playhead_from_graph(&mut self, position: gpui::Point<Pixels>, cx: &mut Context<Self>) {
        if let Some(frame) = self.frame_at_graph_position(position, cx) {
            self.transport
                .update(cx, |transport, cx| transport.set_playhead(frame, cx));
        }
    }

    pub(in crate::ui::panels::animation_curve) fn finish_playhead_scrub(
        &mut self,
        cx: &mut Context<Self>,
    ) {
        self.transport.update(cx, |transport, cx| {
            transport.end_scrub(ScrubSource::AnimationCurve, cx);
        });
    }
}

pub(in crate::ui::panels::animation_curve) fn point_layout(
    position: [f32; 2],
    radius: f32,
) -> ([f32; 2], f32, f32) {
    let screen = position.map(|value| {
        if value.abs() <= AnimationCurveEditor::SCREEN_EDGE_EPSILON {
            0.
        } else if (value - 1.).abs() <= AnimationCurveEditor::SCREEN_EDGE_EPSILON {
            1.
        } else {
            value
        }
    });
    (
        screen,
        AnimationCurveEditor::GRAPH_INSET_LEFT * (1. - screen[0])
            - AnimationCurveEditor::GRAPH_INSET_RIGHT * screen[0]
            - radius,
        AnimationCurveEditor::GRAPH_INSET_BOTTOM * (1. - screen[1])
            - AnimationCurveEditor::GRAPH_INSET_TOP * screen[1]
            - radius,
    )
}

pub(in crate::ui::panels::animation_curve) fn screen_position_is_visible(screen: [f32; 2]) -> bool {
    let visible =
        -AnimationCurveEditor::SCREEN_EDGE_EPSILON..=1. + AnimationCurveEditor::SCREEN_EDGE_EPSILON;
    visible.contains(&screen[0]) && visible.contains(&screen[1])
}

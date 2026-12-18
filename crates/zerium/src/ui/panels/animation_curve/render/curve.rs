use super::normalized_value;
use crate::ui::panels::animation_curve::*;

impl GraphSegment {
    pub(super) fn handle_position(&self, handle: BezierHandle) -> Option<[f32; 2]> {
        let SegmentInterpolation::Custom(curve) = self.interpolation else {
            return None;
        };
        let local = curve.handle(handle);
        let [start, end] = self.endpoints;
        Some([
            start[0] + (end[0] - start[0]) * local[0],
            start[1] + (end[1] - start[1]) * local[1],
        ])
    }

    /// Off-screen controls are marked where their guide reaches the plot edge.
    pub(super) fn handle_display_position(&self, handle: BezierHandle) -> Option<[f32; 2]> {
        let position = self.handle_position(handle)?;
        let edge = position[1].clamp(0., 1.);
        if edge == position[1] {
            return Some(position);
        }
        let stop = match handle {
            BezierHandle::Out => self.endpoints[0],
            BezierHandle::In => self.endpoints[1],
        };
        let span = position[1] - stop[1];
        let progress = if span.abs() <= f32::EPSILON {
            1.
        } else {
            ((edge - stop[1]) / span).clamp(0., 1.)
        };
        Some([stop[0] + (position[0] - stop[0]) * progress, edge])
    }

    pub(in crate::ui::panels::animation_curve) fn local_handle_position(
        &self,
        point: [f32; 2],
    ) -> [f32; 2] {
        // Every segment spans normalized time 0..1; only its value axis is scaled.
        let [start, end] = self.endpoints;
        let dy = end[1] - start[1];
        [
            point[0].clamp(0., 1.),
            if dy.abs() <= f32::EPSILON {
                point[1]
            } else {
                (point[1] - start[1]) / dy
            },
        ]
    }

    pub(super) fn evaluate(&self, progress: f32) -> f32 {
        let progress = progress.clamp(0., 1.);
        let [start, end] = self.endpoints;
        if progress <= start[0] {
            return start[1];
        }
        if progress >= end[0] {
            return end[1];
        }
        let span = end[0] - start[0];
        if span <= 0. {
            return start[1];
        }
        let local = (progress - start[0]) / span;
        let eased = self.interpolation.evaluate(local);
        start[1] + (end[1] - start[1]) * eased
    }

    /// Approximate smooth curves while preserving horizontal and vertical steps.
    pub(super) fn polyline(&self, plot_width: f32) -> Vec<[f32; 2]> {
        let [start, end] = self.endpoints;
        let visible_pixels = plot_width * (end[0] - start[0]).abs();
        let samples = ((visible_pixels * 1.5).ceil() as u64).clamp(16, 4096);
        let mut points = vec![start];
        if let Some(count) = self.interpolation.step_count() {
            // Coalesce subpixel steps while preserving each visible jump.
            let count = u64::from(count.get());
            let samples = count.min(samples);
            let mut previous_y = start[1];
            for step in 1..=samples {
                let progress = (step * count / samples) as f32 / count as f32;
                let x = start[0] + (end[0] - start[0]) * progress;
                let y = start[1] + (end[1] - start[1]) * progress;
                points.push([x, previous_y]);
                points.push([x, y]);
                previous_y = y;
            }
        } else {
            for step in 1..=samples {
                let x = start[0] + (end[0] - start[0]) * step as f32 / samples as f32;
                points.push([x, self.evaluate(x)]);
            }
        }
        points
    }

    fn value_range(&self, include_handles: bool) -> [f32; 2] {
        let samples = (0..=64).map(|index| self.evaluate(index as f32 / 64.));
        let handles = [BezierHandle::Out, BezierHandle::In]
            .into_iter()
            .filter(|_| include_handles)
            .filter_map(|handle| self.handle_position(handle).map(|point| point[1]));
        let (minimum, maximum) = samples
            .chain(handles)
            .chain(self.endpoints.iter().map(|stop| stop[1]))
            .fold((f32::INFINITY, f32::NEG_INFINITY), |(min, max), value| {
                (min.min(value), max.max(value))
            });
        let padding = ((maximum - minimum) * 0.15).max(0.1);
        [minimum - padding, maximum + padding]
    }
}

impl SelectedCurve {
    pub(in crate::ui::panels::animation_curve) fn segment_frame_at_progress(
        &self,
        progress: f32,
    ) -> Frame {
        let from = self.source_stop_frames[self.source_segment];
        let to = self.source_stop_frames[self.source_segment + 1];
        let offset = Frame::new(((to - from).get() as f64 * f64::from(progress)).round() as i128);
        from.saturating_add(offset).min(to)
    }

    pub(in crate::ui::panels::animation_curve) fn frame_at_pattern_frame(
        &self,
        frame: Frame,
    ) -> Option<Frame> {
        self.clock.first_occurrence(
            frame,
            self.clip_start,
            Frame::new(
                self.clip_start
                    .get()
                    .saturating_add(self.clip_duration.get() - 1),
            ),
        )
    }

    pub(in crate::ui::panels::animation_curve) fn stop_positions(&self) -> Vec<f32> {
        let span = self
            .source_stop_frames
            .last()
            .expect("track endpoints")
            .get() as f64;
        self.source_stop_frames
            .iter()
            .map(|frame| (frame.get() as f64 / span) as f32)
            .collect()
    }

    fn fitted_value_range(&self, include_handles: bool) -> [f64; 2] {
        self.curve
            .value_range(include_handles)
            .map(|value| self.value_min + (self.value_max - self.value_min) * f64::from(value))
    }

    fn set_value_range(&mut self, [minimum, maximum]: [f64; 2]) {
        for stop in &mut self.curve.endpoints {
            let value = self.value_min + (self.value_max - self.value_min) * f64::from(stop[1]);
            stop[1] = normalized_value(value, minimum, maximum);
        }
        self.value_min = minimum;
        self.value_max = maximum;
    }
}

impl AnimationCurveEditor {
    pub(in crate::ui) fn has_visible_curve(&self, cx: &App) -> bool {
        self.selection.read(cx).address().is_some_and(|address| {
            let editor = self.editor.read(cx);
            editor.is_item_selected(address.item_id())
                && editor
                    .item(address.item_id())
                    .is_some_and(|item| item.contains(editor.playhead()))
                && editor.animation_track(address).is_some()
        })
    }

    pub(in crate::ui::panels::animation_curve) fn selected_curve(
        &self,
        cx: &App,
    ) -> Option<SelectedCurve> {
        if let GraphInteraction::HandleDrag { view, .. } = &self.graph_interaction {
            let editor = self.editor.read(cx);
            let track = editor.animation_track(&view.address)?;
            let mut selected = view.as_ref().clone();
            selected.curve.interpolation = track.segment_interpolation(view.source_segment)?;
            return Some(selected);
        }
        let mut selected = self.source_curve(cx)?;
        let include_handles = if let SegmentInterpolation::Custom(_) = selected.curve.interpolation
        {
            self.handle_fit_target
                .as_ref()
                .is_some_and(|target| target.matches(&selected))
        } else {
            false
        };
        selected.set_value_range(selected.fitted_value_range(include_handles));
        Some(selected)
    }

    fn source_curve(&self, cx: &App) -> Option<SelectedCurve> {
        let selection = self.selection.read(cx);
        let editor = self.editor.read(cx);
        SelectedCurve::for_segment(
            editor,
            selection.address()?.clone(),
            selection.focused_segment(editor)?,
        )
    }

    pub(super) fn fit_value_view(&mut self, include_handles: bool, cx: &mut Context<Self>) {
        self.handle_fit_target = if include_handles {
            self.source_curve(cx).and_then(|selected| {
                if let SegmentInterpolation::Custom(_) = selected.curve.interpolation {
                    Some(selected.segment_identity())
                } else {
                    None
                }
            })
        } else {
            None
        };
        cx.notify();
    }
}

pub(super) fn format_number(value: impl Into<f64>) -> String {
    let mut value = format!("{:.4}", value.into());
    while value.contains('.') && value.ends_with('0') {
        value.pop();
    }
    if value.ends_with('.') {
        value.pop();
    }
    if value == "-0" {
        value = "0".to_owned();
    }
    value
}

impl SelectedCurve {
    fn for_segment(
        editor: &TimelineEditor,
        address: ScalarAddress,
        source_segment: usize,
    ) -> Option<Self> {
        let item = editor.item(address.item_id())?;
        if !editor.is_item_selected(item.id()) {
            return None;
        }
        let label = animation_property_label(editor, &address)?;
        let track = editor.animation_track(&address)?;
        let clock = item.animation_clock(track, editor.frame_rate());
        let source_frame = clock.local_frame_at(editor.playhead());
        let source_stop_frames = track
            .stops()
            .iter()
            .map(|stop| stop.frame())
            .collect::<Vec<_>>();
        let source_frame_start = track.stops().get(source_segment)?.frame();
        let source_frame_end = track.stops().get(source_segment + 1)?.frame();
        let segment_duration = source_frame_end - source_frame_start;
        let playhead_frame = source_frame.clamp(source_frame_start, source_frame_end);
        let playhead_progress = ((playhead_frame - source_frame_start).get() as f64
            / segment_duration.get() as f64) as f32;
        let numeric_stops = [source_segment, source_segment + 1]
            .map(|index| track.stops()[index].value().as_number());
        let (value_min, value_max, endpoints, axis_suffix) =
            if let [Some(start), Some(end)] = numeric_stops {
                let spec = numeric_input_spec(editor.scalar_schema(&address)?)?;
                let minimum = start.min(end);
                let maximum = start.max(end);
                let padding = if maximum == minimum {
                    (spec.step * 10.).max(minimum.abs() * 0.1).max(1.)
                } else {
                    0.
                };
                let from = minimum - padding;
                let to = maximum + padding;
                let endpoints = [
                    [0., normalized_value(start, from, to)],
                    [1., normalized_value(end, from, to)],
                ];
                (from, to, endpoints, spec.suffix)
            } else {
                (0., 100., [[0., 0.], [1., 1.]], "%".to_owned())
            };
        let curve = GraphSegment {
            endpoints,
            interpolation: track.segment_interpolation(source_segment)?,
        };
        let frame_rate = editor.frame_rate();
        let segment_start = clock.key_time_at(source_frame_start);
        let axis_start = if track.repeat().mode() != RepeatMode::None {
            segment_start - clock.start_time()
        } else {
            segment_start
        };
        Some(Self {
            address,
            label,
            value_min,
            value_max,
            curve,
            axis_suffix,
            source_segment,
            source_stop_frames,
            source_playhead_progress: (source_frame.get() as f64 / track.span().get() as f64)
                as f32,
            playhead_progress,
            clock,
            repeat: track.repeat(),
            clip_start: item.start(),
            clip_duration: item.duration(),
            axis_start,
            segment_duration,
            frame_rate,
        })
    }
}

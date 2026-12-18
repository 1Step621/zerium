use super::CurveGrid;
use crate::ui::panels::animation_curve::*;

pub(super) fn graph_canvas(
    curve: GraphSegment,
    playhead_progress: f32,
    grid: CurveGrid,
    editor: Entity<AnimationCurveEditor>,
) -> impl IntoElement {
    canvas(
        move |bounds, _, cx| {
            editor.update(cx, |editor, cx| {
                if editor.graph_bounds != Some(bounds) {
                    editor.graph_bounds = Some(bounds);
                    cx.notify();
                }
            });
        },
        move |bounds, (), window, cx| {
            let colors = cx.theme().colors;
            let geometry = GraphGeometry::new(bounds);
            let width = geometry.plot.size.width;
            let to_point = |position| geometry.position(position);
            let scale = window.scale_factor();
            let pixel = px(1. / scale);
            let to_grid_point = |position| {
                let position = to_point(position);
                point(
                    px((f32::from(position.x) * scale).floor() / scale) + pixel * 0.5,
                    px((f32::from(position.y) * scale).floor() / scale) + pixel * 0.5,
                )
            };

            window.with_content_mask(
                Some(gpui::ContentMask {
                    bounds: geometry.plot,
                }),
                |window| {
                    let mut minor_grid_path = PathBuilder::stroke(pixel);
                    for x in &grid.frame_ticks {
                        minor_grid_path.move_to(to_grid_point([*x, 0.]));
                        minor_grid_path.line_to(to_grid_point([*x, 1.]));
                    }
                    if let Ok(path) = minor_grid_path.build() {
                        window.paint_path(path, colors.border.opacity(0.20));
                    }

                    let mut major_grid_path = PathBuilder::stroke(pixel);
                    for x in &grid.beat_ticks {
                        major_grid_path.move_to(to_grid_point([*x, 0.]));
                        major_grid_path.line_to(to_grid_point([*x, 1.]));
                    }
                    for (_, normalized) in &grid.values {
                        major_grid_path.move_to(to_grid_point([0., *normalized]));
                        major_grid_path.line_to(to_grid_point([1., *normalized]));
                    }
                    if let Ok(path) = major_grid_path.build() {
                        window.paint_path(path, colors.border.opacity(0.45));
                    }

                    let mut playhead_path = PathBuilder::stroke(px(1.));
                    playhead_path.move_to(to_point([playhead_progress, 0.]));
                    playhead_path.line_to(to_point([playhead_progress, 1.]));
                    if let Ok(path) = playhead_path.build() {
                        window.paint_path(path, colors.primary.opacity(0.75));
                    }

                    let plot_width = f32::from(width).max(1.);
                    let [start, end] = curve.endpoints;
                    let mut handle_path = PathBuilder::stroke(px(1.));
                    for (stop, side) in [(start, BezierHandle::Out), (end, BezierHandle::In)] {
                        if let Some(handle) = curve.handle_position(side) {
                            handle_path.move_to(to_point(stop));
                            handle_path.line_to(to_point(handle));
                        }
                    }
                    if let Ok(path) = handle_path.build() {
                        window.paint_path(path, colors.primary.opacity(0.65));
                    }

                    let mut curve_path = PathBuilder::stroke(px(2.));
                    let mut points = curve.polyline(plot_width).into_iter();
                    if let Some(start) = points.next() {
                        curve_path.move_to(to_point(start));
                    }
                    for point in points {
                        curve_path.line_to(to_point(point));
                    }
                    if let Ok(path) = curve_path.build() {
                        window.paint_path(path, colors.primary);
                    }
                },
            );
        },
    )
    .absolute()
    .size_full()
}

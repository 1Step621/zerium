use gpui::{
    DispatchPhase, HitboxBehavior, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    PathBuilder, Window, canvas, fill, quad,
};

use crate::ui::components::operation_hints::register_hints;

use super::*;
use kurbo::PathEl;

impl PreviewEditorOverlay {
    fn paint(
        &self,
        screen: Affine,
        bounds: Bounds<Pixels>,
        color: Hsla,
        target: Option<&Hit>,
        window: &mut Window,
    ) {
        for guide in &self.guides {
            paint_guide(guide, screen, color, window);
        }
        if let Some(rect) = self.bounds {
            window.paint_quad(quad(
                Bounds::from_corners(
                    pixels(screen * rect.origin()),
                    pixels(screen * Vertex::new(rect.x1, rect.y1)),
                ),
                px(0.),
                gpui::transparent_black(),
                px(1.),
                color.opacity(0.6),
                Default::default(),
            ));
        }
        for &p in &self.points {
            paint_point(pixels(screen * p), color, window);
        }
        for handle in &self.handles {
            let pos = pixels(screen * handle.position);
            let highlighted = match target {
                Some(Hit::Handle(target, axes)) if handle.target.same_target(target) => Some(*axes),
                _ => None,
            };
            if matches!(handle.target.value_kind(), Some(ValueKind::Corner { .. })) {
                paint_control(pos, None, highlighted.map(|_| bounds), color, window);
            } else {
                for axis in 0..2 {
                    if handle.target.axes().includes(axis) {
                        let active = highlighted.is_some_and(|axes| axes.includes(axis));
                        paint_control(pos, Some(axis), active.then_some(bounds), color, window);
                    }
                }
            }
        }
    }
}

impl Preview {
    fn editor_controls(
        &self,
        overlays: Vec<PreviewEditorOverlay>,
        resolution: ProjectResolution,
        color: Hsla,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let preview = cx.entity();
        let editor = self.editor.read(cx);
        let context = editor.edit_context();
        let frame = editor.playhead();
        let active = self.editor_drag.as_ref().map(|drag| drag.drag.hit());
        let overlays = Rc::new(overlays);
        canvas(
            |_, window, _| {
                // Handles can extend beyond the image into the clipped preview pane.
                window.insert_hitbox(window.content_mask().bounds, HitboxBehavior::Normal)
            },
            move |bounds, hitbox, window, cx| {
                let screen = scene_to_screen(bounds, resolution);
                let hovered = if active.is_none() && hitbox.is_hovered(window) {
                    PreviewEditorOverlay::hit(&overlays, screen, bounds, window.mouse_position())
                } else {
                    None
                };
                let target = active.as_ref().or(hovered.as_ref());
                if let Some(hit) = target {
                    register_hints(&hitbox, hit.hints(), window, cx);
                }
                let cursor = target.map_or(CursorStyle::Arrow, Hit::cursor);
                if active.is_some() {
                    window.set_window_cursor_style(cursor);
                } else {
                    window.set_cursor_style(cursor, &hitbox);
                }
                for overlay in overlays.iter() {
                    overlay.paint(screen, bounds, color, target, window);
                }
                window.on_mouse_event({
                    let preview = preview.clone();
                    let overlays = overlays.clone();
                    let hitbox = hitbox.clone();
                    move |event: &MouseDownEvent, phase, window, cx| {
                        if phase != DispatchPhase::Bubble
                            || event.button != MouseButton::Left
                            || !hitbox.is_hovered(window)
                        {
                            return;
                        }
                        let Some(op) =
                            PreviewEditorOverlay::hit(&overlays, screen, bounds, event.position)
                                .and_then(|hit| hit.operation(event))
                        else {
                            return;
                        };
                        preview.update(cx, |preview, cx| {
                            let editor = preview.editor.read(cx);
                            if !context.is_current(editor) || editor.playhead() != frame {
                                return;
                            }
                            preview.editor_focus.focus(window, cx);
                            preview.begin_editor_edit(op, screen, event, cx);
                        });
                        cx.stop_propagation();
                    }
                });
                window.on_mouse_event({
                    let preview = preview.clone();
                    move |event: &MouseUpEvent, phase, _, cx| {
                        if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                            preview.update(cx, |preview, cx| preview.end_editor_drag(cx));
                        }
                    }
                });
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    if preview.read(cx).editor_drag.is_some() {
                        preview.update(cx, |preview, cx| {
                            if event.pressed_button == Some(MouseButton::Left) {
                                preview.update_handle_drag(event.position, event.modifiers, cx);
                            } else {
                                preview.end_editor_drag(cx);
                            }
                        });
                        cx.stop_propagation();
                        return;
                    }
                    let target = if hitbox.is_hovered(window) {
                        PreviewEditorOverlay::hit(&overlays, screen, bounds, event.position)
                    } else {
                        None
                    };
                    let changed = match (&hovered, &target) {
                        (None, None) => false,
                        (Some(a), Some(b)) => !a.same_target(b),
                        _ => true,
                    };
                    if changed {
                        cx.notify(preview.entity_id());
                    }
                });
            },
        )
        .absolute()
        .inset_0()
        .size_full()
    }

    pub(in crate::ui::panels::preview) fn editor_overlay(
        &mut self,
        resolution: ProjectResolution,
        color: Hsla,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        let overlays = self.selected_editor_overlays(cx);
        if self.editor_drag.as_ref().is_some_and(|drag| {
            !drag.is_current(self.editor.read(cx))
                || !overlays.iter().any(|overlay| drag.matches_overlay(overlay))
        }) {
            self.end_editor_drag(cx);
        }
        if overlays.is_empty() {
            return None;
        }
        Some(
            div()
                .absolute()
                .inset_0()
                .track_focus(&self.editor_focus)
                .on_modifiers_changed(cx.listener(|this, _, window, cx| {
                    if this
                        .editor_drag
                        .as_ref()
                        .is_some_and(|drag| drag.snap.is_some())
                        && window.pressed_mouse_button() == Some(MouseButton::Left)
                    {
                        this.update_handle_drag(window.mouse_position(), window.modifiers(), cx);
                    }
                }))
                .child(self.editor_controls(overlays, resolution, color, cx)),
        )
    }
}

fn paint_point(position: Point<Pixels>, color: Hsla, window: &mut Window) {
    let diameter = px(5.);
    let dot = Bounds::centered_at(position, size(diameter, diameter));
    window.paint_quad(fill(dot, color).corner_radii(diameter / 2.));
}

fn paint_control(
    position: Point<Pixels>,
    axis: Option<usize>,
    guides: Option<Bounds<Pixels>>,
    color: Hsla,
    window: &mut Window,
) {
    if let Some(bounds) = guides {
        for direction in 0..2 {
            if axis.is_some_and(|axis| axis != direction) {
                continue;
            }
            let line = if direction == 0 {
                Bounds::new(
                    point(position.x, bounds.origin.y),
                    size(px(1.), bounds.size.height),
                )
            } else {
                Bounds::new(
                    point(bounds.origin.x, position.y),
                    size(bounds.size.width, px(1.)),
                )
            };
            window.paint_quad(fill(line, color.opacity(0.6)));
        }
    }
    let extent = match axis {
        Some(0) => size(px(2.), px(12.)),
        Some(_) => size(px(12.), px(2.)),
        None => size(px(6.), px(6.)),
    };
    window.paint_quad(fill(Bounds::centered_at(position, extent), color));
}

fn paint_guide(guide: &BezPath, screen: Affine, color: Hsla, window: &mut Window) {
    let pos = |p: Vertex| pixels(screen * p);
    let mut builder = PathBuilder::stroke(px(1.5));
    for el in guide.iter() {
        match el {
            PathEl::MoveTo(p) => builder.move_to(pos(p)),
            PathEl::LineTo(p) => builder.line_to(pos(p)),
            PathEl::CurveTo(a, b, p) => builder.cubic_bezier_to(pos(p), pos(a), pos(b)),
            PathEl::QuadTo(a, p) => builder.curve_to(pos(p), pos(a)),
            PathEl::ClosePath => builder.close(),
        }
    }
    if let Ok(path) = builder.build() {
        window.paint_path(path, color.opacity(0.75));
    }
}

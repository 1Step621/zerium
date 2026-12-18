use super::{DragEdit, DragSource};
use ::ui::ThemeColor;
use gpui::{
    Bounds, ContentMask, Context, CursorStyle, MouseButton, PathBuilder, Pixels, Window, canvas,
    div, fill, point, prelude::*, px, size,
};
use rust_i18n::t;

use crate::ui::{
    components::{
        operation_hints::{Hint, OperationHintExt as _},
        pane::PANE_HEADER_HEIGHT,
    },
    panels::timeline::{LAYER_HEADER_WIDTH, Timeline},
};

impl Timeline {
    fn stretch_position(&self, viewport_width: f32, cx: &Context<Self>) -> Option<f32> {
        let editor = self.editor.read(cx);
        let scene_id = editor.active_scene_id();
        if scene_id == editor.main_scene_id() {
            return None;
        }
        let scene = editor.active_scene();
        let point = scene.stretch_point();
        let x = self.viewport.x_at_frame(point);
        if x < -7. || x > viewport_width + 7. {
            return None;
        }
        Some(x)
    }

    pub(crate) fn stretch_overlay(
        &self,
        colors: ThemeColor,
        viewport_width: f32,
        cx: &Context<Self>,
    ) -> Option<impl IntoElement> {
        let x = self.stretch_position(viewport_width, cx)?;
        Some(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    window.with_content_mask(Some(ContentMask { bounds }), |window| {
                        paint_stretch_indicator(
                            Bounds::new(
                                bounds.origin + point(px(x - 7.), px(0.)),
                                size(px(14.), bounds.size.height),
                            ),
                            colors,
                            window,
                        );
                    });
                },
            )
            .absolute()
            .top(px(PANE_HEADER_HEIGHT))
            .left(px(LAYER_HEADER_WIDTH))
            .right_0()
            .bottom_0(),
        )
    }

    pub(crate) fn stretch_marker(
        &self,
        colors: ThemeColor,
        viewport_width: f32,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        let x = self.stretch_position(viewport_width, cx)?;
        let context = self.editor.read(cx).edit_context();
        Some(
            div()
                .id("scene-stretch-point")
                .absolute()
                .top_0()
                .bottom_0()
                .left(px(x - 7.))
                .w(px(14.))
                .cursor(CursorStyle::ResizeLeftRight)
                .hover(move |style| style.bg(colors.primary.opacity(0.12)))
                .child(stretch_indicator(colors))
                .tooltip(|window, cx| {
                    ::ui::tooltip::Tooltip::new(t!("timeline.stretch_point_tooltip").to_string())
                        .build(window, cx)
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        if !context.is_current(this.editor.read(cx)) {
                            return;
                        }
                        this.stop_playback(cx);
                        this.editor
                            .update(cx, |editor, _| editor.finish_history_group());
                        this.drag =
                            Some(DragEdit::Stretch(this.editor.read(cx).begin_edit_gesture()));
                    }),
                )
                .on_drag(DragSource::new(cx), |source, _, _, cx| source.preview(cx))
                .operation_hints([
                    Hint::gesture(
                        rust_i18n::t!("hints.drag").to_string(),
                        rust_i18n::t!("hints.move_stretch_point").to_string(),
                        gpui::Modifiers::default(),
                    ),
                    Hint::gesture(
                        rust_i18n::t!("hints.drag").to_string(),
                        rust_i18n::t!("hints.no_snap").to_string(),
                        gpui::Modifiers::alt(),
                    ),
                ]),
        )
    }
}

fn stretch_indicator(colors: ThemeColor) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| paint_stretch_indicator(bounds, colors, window),
    )
    .absolute()
    .size_full()
}

fn paint_stretch_indicator(bounds: Bounds<Pixels>, colors: ThemeColor, window: &mut Window) {
    window.paint_quad(fill(
        Bounds::new(
            point(bounds.origin.x + px(4.), bounds.origin.y),
            size(px(6.), bounds.size.height),
        ),
        colors.background,
    ));
    let mut lines = PathBuilder::stroke(px(1.5));
    for offset in [4., 10.] {
        lines.move_to(point(bounds.origin.x + px(offset), bounds.origin.y));
        lines.line_to(point(bounds.origin.x + px(offset), bounds.bottom_right().y));
    }
    if let Ok(path) = lines.build() {
        window.paint_path(path, colors.primary.opacity(0.4));
    }
}

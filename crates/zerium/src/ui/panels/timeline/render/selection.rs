use ::ui::ThemeColor;
use gpui::{Context, DispatchPhase, MouseMoveEvent, MouseUpEvent, canvas, prelude::*, px, quad};

use crate::ui::panels::timeline::Timeline;

impl Timeline {
    pub(super) fn selection_overlay(
        &self,
        colors: ThemeColor,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let selection = self.marquee_bounds();
        let timeline = cx.entity();
        canvas(
            |_, _, _| (),
            move |_, _, window, _| {
                if let Some(bounds) = selection {
                    window.paint_quad(quad(
                        bounds,
                        px(0.),
                        colors.primary.opacity(0.12),
                        px(1.),
                        colors.primary,
                        Default::default(),
                    ));
                }
                // Register before a press so short gestures do not depend on a repaint.
                let moving = timeline.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture {
                        moving.update(cx, |this, cx| this.move_selection(event, window, cx));
                    }
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture {
                        timeline.update(cx, |this, cx| this.finish_selection(event, window, cx));
                    }
                });
            },
        )
        .absolute()
        .inset_0()
    }
}

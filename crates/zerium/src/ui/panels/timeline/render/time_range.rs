use gpui::{Context, Div, Hsla, MouseButton, div, prelude::*, px};

use crate::ui::panels::timeline::Timeline;

impl Timeline {
    pub(super) fn range_marker(
        &self,
        color: Hsla,
        width: f32,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let range = self.time_selection.as_ref()?;
        let start = self.viewport.x_at_frame(range.start);
        let end = self.viewport.x_at_frame(range.end);
        if end < 0. || start > width {
            return None;
        }
        let left = start.max(0.);
        let right = end.min(width);
        let mut marker = div().absolute().inset_0().child(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(px(left))
                .w(px((right - left).max(1.)))
                .bg(color.opacity(0.20))
                .border_b_2()
                .border_color(color),
        );
        // Keep the two hit targets separate even for a single-frame selection.
        let middle = (start + end) / 2.;
        for (id, x, anchor, min, max) in [
            (
                "range-start",
                start,
                range.end,
                start - 5.,
                middle.min(start + 5.),
            ),
            (
                "range-end",
                end,
                range.start,
                middle.max(end - 5.),
                end + 5.,
            ),
        ] {
            if !(0. ..=width).contains(&x) {
                continue;
            }
            marker = marker.child(
                div()
                    .id(id)
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(min))
                    .w(px(max - min))
                    .cursor(gpui::CursorStyle::ResizeLeftRight)
                    .hover(move |style| style.bg(color.opacity(0.3)))
                    .child(
                        div()
                            .absolute()
                            .left(px(x - min - 1.))
                            .w(px(2.))
                            .h_full()
                            .bg(color),
                    )
                    .child(
                        div()
                            .absolute()
                            .bottom_0()
                            .left(px(x - min - 4.))
                            .w(px(8.))
                            .h(px(5.))
                            .bg(color),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event, window, cx| {
                            this.begin_time_selection(Some(anchor), event, window, cx);
                        }),
                    ),
            );
        }
        Some(marker)
    }
}

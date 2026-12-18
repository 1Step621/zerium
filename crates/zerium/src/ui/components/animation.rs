//! Keyframe markers independent of the animation model.
use ::ui::{Icon, IconName, ThemeColor};
use gpui::{AnyElement, PathBuilder, canvas, div, point, prelude::*, px};

pub(crate) fn animation_stop_marker(fixed: bool, selected: bool, colors: ThemeColor) -> AnyElement {
    if fixed {
        div()
            .size(px(6.))
            .rounded_sm()
            .bg(colors.muted_foreground)
            .into_any_element()
    } else {
        let background = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let position = |x: f32, y: f32| {
                    bounds.origin
                        + point(
                            bounds.size.width * (x / 24.),
                            bounds.size.height * (y / 24.),
                        )
                };
                // Fill the icon's interior; the original SVG still draws its outline.
                let mut path = PathBuilder::fill();
                path.move_to(position(20.777, 13.3453));
                path.line_to(position(13.4799, 21.3721));
                path.cubic_bezier_to(
                    position(10.5201, 21.3721),
                    position(12.6864, 22.245),
                    position(11.3136, 22.245),
                );
                path.line_to(position(3.22304, 13.3453));
                path.cubic_bezier_to(
                    position(3.22304, 10.6547),
                    position(2.52955, 12.5825),
                    position(2.52955, 11.4175),
                );
                path.line_to(position(10.5201, 2.62787));
                path.cubic_bezier_to(
                    position(13.4799, 2.62787),
                    position(11.3136, 1.755),
                    position(12.6864, 1.755),
                );
                path.line_to(position(20.777, 10.6547));
                path.cubic_bezier_to(
                    position(20.777, 13.3453),
                    position(21.4705, 11.4175),
                    position(21.4705, 12.5825),
                );
                path.close();
                if let Ok(path) = path.build() {
                    window.paint_path(path, colors.background);
                }
            },
        )
        .absolute()
        .size_full();
        div()
            .relative()
            .size(px(11.))
            .flex_none()
            .child(background)
            .child(
                Icon::new(IconName::Keyframe)
                    .size(px(11.))
                    .text_color(if selected {
                        colors.primary
                    } else {
                        colors.foreground
                    }),
            )
            .into_any_element()
    }
}

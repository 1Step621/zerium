use super::super::controls::CurveField;
use gpui::{Div, Stateful};
use rust_i18n::t;

use crate::ui::{
    components::input::choice::choice_menu,
    panels::animation_curve::{interaction::AnimationActionTarget, *},
};

fn interpolation_label(interpolation: SegmentInterpolation) -> String {
    match interpolation {
        SegmentInterpolation::Linear => t!("curve.linear").to_string(),
        SegmentInterpolation::Hold => t!("curve.hold").to_string(),
        SegmentInterpolation::Steps { .. } => t!("curve.steps").to_string(),
        SegmentInterpolation::Custom(_) => t!("curve.custom").to_string(),
        SegmentInterpolation::Ease { family, direction } => format!("{family} {direction}"),
    }
}

fn interpolation_options(current: SegmentInterpolation) -> Vec<SegmentInterpolation> {
    let steps = match current {
        SegmentInterpolation::Steps { .. } => current,
        _ => SegmentInterpolation::Steps {
            count: std::num::NonZeroU32::new(4).unwrap(),
        },
    };
    let mut options = vec![
        SegmentInterpolation::Linear,
        SegmentInterpolation::Hold,
        steps,
        SegmentInterpolation::Custom(Default::default()),
    ];
    for family in [
        EasingFamily::Bezier,
        EasingFamily::Sine,
        EasingFamily::Quad,
        EasingFamily::Bounce,
        EasingFamily::Elastic,
    ] {
        for direction in [
            EasingDirection::In,
            EasingDirection::Out,
            EasingDirection::InOut,
        ] {
            options.push(SegmentInterpolation::Ease { family, direction });
        }
    }
    options
}

fn repeat_mode_label(value: RepeatMode) -> String {
    match value {
        RepeatMode::None => t!("curve.repeat_none"),
        RepeatMode::Loop => t!("curve.repeat_loop"),
        RepeatMode::PingPong => t!("curve.repeat_ping_pong"),
    }
    .to_string()
}

impl AnimationCurveEditor {
    pub(super) fn render_graph_controls(
        &self,
        selected: &SelectedCurve,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let step_controls = self.step_controls(selected, cx);
        let interpolation = selected.curve.interpolation;
        let target = AnimationActionTarget::new(selected.address.clone(), self.editor.read(cx));
        let source_segment = selected.source_segment;
        let checked_option = if let SegmentInterpolation::Custom(_) = interpolation {
            SegmentInterpolation::Custom(Default::default())
        } else {
            interpolation
        };
        let options = interpolation_options(interpolation)
            .into_iter()
            .map(|option| (option, interpolation_label(option)));
        let interpolation_selector = choice_menu(
            Button::new("animation-interpolation")
                .outline()
                .flex_none()
                .label(interpolation_label(interpolation))
                .tooltip(t!("curve.edit_scope_hint").to_string()),
            Some(checked_option),
            options,
            cx.listener(move |editor, option: &SegmentInterpolation, _, cx| {
                editor.set_interpolation(&target, source_segment, *option, cx);
            }),
        )
        .anchor(Corner::BottomRight);
        let fitting_handles = self.handle_fit_target.is_some();
        let (fit_icon, fit_label) = if fitting_handles {
            (IconName::EaseCurveControlPoints, t!("curve.fit_handles"))
        } else {
            (IconName::EaseInOut, t!("curve.fit_curve"))
        };
        let fit_selector = choice_menu(
            Button::new("animation-value-view")
                .outline()
                .flex_none()
                .child(Icon::new(fit_icon).small())
                .tooltip(format!("{}: {}", t!("curve.value_view"), fit_label)),
            Some(fitting_handles),
            [
                (false, t!("curve.fit_curve").to_string()),
                (true, t!("curve.fit_handles").to_string()),
            ],
            cx.listener(|editor, include_handles: &bool, _, cx| {
                editor.fit_value_view(*include_handles, cx)
            }),
        )
        .anchor(Corner::BottomRight);
        div()
            .id("animation-interval-controls")
            .absolute()
            .right(px(Self::GRAPH_INSET_RIGHT + 8.))
            .bottom(px(Self::GRAPH_INSET_BOTTOM + 8.))
            .flex()
            .items_center()
            .gap_1()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(interpolation_selector)
            .children(step_controls)
            .map(|controls| {
                if let SegmentInterpolation::Custom(_) = selected.curve.interpolation {
                    controls.child(fit_selector)
                } else {
                    controls
                }
            })
            .into_any_element()
    }

    fn step_controls(
        &self,
        selected: &SelectedCurve,
        cx: &Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let SegmentInterpolation::Steps { count } = selected.curve.interpolation else {
            return None;
        };
        let field = CurveField::Steps(selected.segment_identity());
        Some(
            div()
                .id("animation-step-count")
                .flex()
                .flex_none()
                .items_center()
                .w(px(140.))
                .gap_1()
                .text_xs()
                .tooltip(|window, cx| {
                    ::ui::tooltip::Tooltip::new(t!("curve.step_count_hint").to_string())
                        .build(window, cx)
                })
                .child(t!("curve.step_count").to_string())
                .child(self.curve_number(field, i128::from(count.get()), cx))
                .into_any_element(),
        )
    }

    pub(super) fn repeat_controls(
        &self,
        selected: &SelectedCurve,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let repeat = selected.repeat;
        let mode = repeat.mode();
        let target = AnimationActionTarget::new(selected.address.clone(), self.editor.read(cx));
        let selector = choice_menu(
            Button::new("animation-repeat")
                .outline()
                .label(repeat_mode_label(mode))
                .tooltip(t!("curve.repeat_hint").to_string()),
            Some(mode),
            [RepeatMode::None, RepeatMode::Loop, RepeatMode::PingPong]
                .into_iter()
                .map(|option| (option, repeat_mode_label(option))),
            cx.listener(move |editor, option: &RepeatMode, _, cx| {
                editor.set_repeat_mode(&target, *option, cx)
            }),
        )
        .anchor(Corner::TopRight);
        let mut controls = div()
            .id("animation-repeat-controls")
            .when(mode != RepeatMode::None, |this| this.w(px(440.)))
            .max_w_full()
            .min_w_0()
            .flex()
            .items_center()
            .flex_shrink()
            .overflow_x_scroll()
            .gap_2()
            .text_xs()
            .text_color(cx.theme().colors.muted_foreground)
            .whitespace_nowrap()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .child(t!("curve.repeat").to_string())
                    .child(selector),
            );
        if mode != RepeatMode::None {
            let address = &selected.address;
            for (field, value, label) in [
                (
                    CurveField::Period(address.clone()),
                    repeat.period(),
                    t!("curve.period"),
                ),
                (
                    CurveField::Phase(address.clone()),
                    repeat.phase(),
                    t!("curve.phase"),
                ),
            ] {
                controls = controls.child(
                    div()
                        .flex()
                        .items_center()
                        .flex_1()
                        .min_w(px(105.))
                        .gap_1()
                        .child(label.to_string())
                        .child(self.curve_number(field, value.get(), cx)),
                );
            }
        }
        controls
    }
}

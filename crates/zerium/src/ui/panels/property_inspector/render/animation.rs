use ::ui::{
    Icon, IconName, Selectable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    menu::context_menu::ContextMenuExt as _,
};
use gpui::{Div, SharedString, div, prelude::*, px};
use rust_i18n::t;

use crate::ui::panels::property_inspector::{
    control::{ControlMeta, ScalarControl},
    rows::RenderCtx,
};

#[derive(Clone, Copy)]
pub(crate) enum AnimationLabelWidth {
    Content,
    Fill,
}

fn focused_animation_label(
    label: impl Into<SharedString>,
    common: &ControlMeta,
    ctx: &RenderCtx,
    width: AnimationLabelWidth,
    id: SharedString,
) -> gpui::AnyElement {
    let target = common.target.clone();
    let focused = ctx.animation_address.as_ref() == Some(&common.target);
    let inspector = ctx.inspector.clone();
    let menu_inspector = ctx.inspector.clone();
    let menu_target = common.target.clone();
    animation_label_base(label.into(), width, focused, ctx)
        .id(id)
        .when(common.animation.is_supported(), |this| {
            this.context_menu(move |menu, _, cx| {
                menu_inspector.update(cx, |inspector, cx| {
                    inspector.animation_timing_menu(menu, menu_target.clone(), cx)
                })
            })
        })
        .when(common.animation.is_enabled(), |this| {
            this.cursor_pointer().on_click(move |_, _, cx| {
                inspector.update(cx, |inspector, cx| {
                    inspector.select_animation(&target, cx);
                });
            })
        })
        .into_any_element()
}

pub(crate) fn animation_label_base(
    label: SharedString,
    width: AnimationLabelWidth,
    focused: bool,
    ctx: &RenderCtx,
) -> Div {
    let tooltip = label.clone();
    let text = div()
        .min_w_0()
        .flex_1()
        .text_sm()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .when(focused, |this| {
            this.text_color(ctx.colors.accent_foreground)
        })
        .child(label.replace(['\n', '\r'], " "));
    let label = div()
        .min_h(px(24.))
        .min_w_0()
        .flex()
        .items_center()
        .tooltip(move |window, cx| ::ui::tooltip::Tooltip::new(tooltip.clone()).build(window, cx))
        .child(text);
    match width {
        AnimationLabelWidth::Content => label.max_w(px(90.)),
        AnimationLabelWidth::Fill => label.w_0().flex_1(),
    }
}

pub(crate) fn animation_property_label(
    label: impl Into<SharedString>,
    common: &ControlMeta,
    ctx: &RenderCtx,
) -> gpui::AnyElement {
    focused_animation_label(
        label,
        common,
        ctx,
        AnimationLabelWidth::Content,
        format!("property-label-{:?}", common.id()).into(),
    )
}

pub(crate) fn animation_scalar_label(
    common: &ControlMeta,
    ctx: &RenderCtx,
) -> Option<gpui::AnyElement> {
    common.scalar_label.clone().map(|label| {
        focused_animation_label(
            label,
            common,
            ctx,
            AnimationLabelWidth::Content,
            format!("scalar-label-{:?}", common.id()).into(),
        )
    })
}

pub(crate) fn animation_container_label(
    label: impl Into<SharedString>,
    children: &[ScalarControl],
    ctx: &RenderCtx,
    width: AnimationLabelWidth,
    id: SharedString,
) -> gpui::AnyElement {
    if let [child] = children {
        return focused_animation_label(label, &child.meta, ctx, width, id);
    }
    let focused = children
        .iter()
        .any(|child| control_contains_focused_animation(child, ctx));
    animation_label_base(label.into(), width, focused, ctx)
        .id(id)
        .into_any_element()
}

pub(crate) fn control_contains_focused_animation(control: &ScalarControl, ctx: &RenderCtx) -> bool {
    ctx.animation_address.as_ref() == Some(&control.meta.target)
}

pub(crate) fn animation_toggle(common: &ControlMeta, ctx: &RenderCtx) -> Option<Button> {
    if !common.animation.is_supported() || common.is_bound() {
        return None;
    }
    let target = common.target.clone();
    let inspector = ctx.inspector.clone();
    let enabled = common.animation.is_enabled();
    let tooltip = if enabled {
        t!("rows.unanimate")
    } else {
        t!("rows.animate")
    };
    Some(
        Button::new(SharedString::from(format!("toggle-animation-{target:?}")))
            .icon(Icon::new(IconName::Keyframe))
            .small()
            .compact()
            .ghost()
            .selected(enabled)
            .tooltip(tooltip)
            .tab_stop(!common.animation.is_read_only())
            .when(!common.animation.is_read_only(), |button| {
                button.on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    inspector.update(cx, |inspector, cx| {
                        inspector.set_animation_enabled(&target, !enabled, window, cx);
                    });
                })
            }),
    )
}

pub(crate) fn animation_value_inputs(
    inputs: impl IntoIterator<Item = gpui::AnyElement>,
    foreground: gpui::Hsla,
) -> Option<gpui::AnyElement> {
    let mut inputs = inputs.into_iter();
    let start = inputs.next()?;
    let Some(end) = inputs.next() else {
        return Some(start);
    };
    if inputs.next().is_some() {
        return None;
    }
    Some(
        div()
            .min_w_0()
            .flex_1()
            .flex()
            .items_center()
            .gap_1()
            .child(div().w_0().min_w_0().flex_1().flex().child(start))
            .child(
                Icon::new(IconName::ArrowRight)
                    .xsmall()
                    .text_color(foreground),
            )
            .child(div().w_0().min_w_0().flex_1().flex().child(end))
            .into_any_element(),
    )
}

use gpui::{MouseButton, SharedString, div, prelude::*, px};

use crate::ui::{
    components::input::color::ColorInput,
    panels::{
        preview::color_input,
        property_inspector::{
            ControlId,
            control::ControlMeta,
            render::{
                animation::{animation_toggle, animation_value_inputs},
                binding::control_binding_button,
            },
            rows::{PropertyRow, RenderCtx},
        },
    },
};

pub(super) fn color_row(
    common: &ControlMeta,
    value: [f32; 4],
    label: Option<gpui::AnyElement>,
    ctx: &RenderCtx,
) -> PropertyRow {
    let is_bound = common.is_bound();
    let binding_button = control_binding_button(common, ctx);
    let animation_button = animation_toggle(common, ctx);
    let value = color_editor(common, value, ctx);
    let select_inspector = ctx.inspector.clone();
    let select_target = common.target.clone();
    PropertyRow::new(
        label,
        div()
            .min_w_0()
            .flex()
            .items_center()
            .gap_1()
            .when(!is_bound, |this| {
                this.child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .when(!common.animation.is_read_only(), |this| {
                            this.on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                select_inspector.update(cx, |inspector, cx| {
                                    inspector.select_animation(&select_target, cx);
                                });
                            })
                        })
                        .child(value),
                )
            })
            .when_some(animation_button, |this, button| this.child(button))
            .when_some(binding_button, |this, button| this.child(button)),
    )
}

fn color_editor(common: &ControlMeta, value: [f32; 4], ctx: &RenderCtx) -> gpui::AnyElement {
    if common.animation.is_read_only() {
        let color = crate::ui::components::input::color::color_to_hsla(value);
        return div()
            .w_full()
            .h(px(28.))
            .flex()
            .items_center()
            .child(
                div()
                    .size(px(24.))
                    .rounded_md()
                    .border_1()
                    .border_color(ctx.colors.border)
                    .bg(color)
                    .opacity(0.55),
            )
            .into_any_element();
    }
    let stop_inputs = common.animation.stops().iter().filter_map(|stop| {
        let zerium_core::property::ScalarValue::Color(value) = *stop.value() else {
            return None;
        };
        Some(color_field(ControlId::animation_stop(stop), value, ctx))
    });
    animation_value_inputs(stop_inputs, ctx.colors.muted_foreground)
        .unwrap_or_else(|| color_field(common.id(), value, ctx))
}

fn color_field(id: ControlId, value: [f32; 4], ctx: &RenderCtx) -> gpui::AnyElement {
    let value = crate::ui::components::input::color::color_to_hsla(value);
    let key = SharedString::from(format!("input-{}-{id:?}", ctx.input_generation));
    ColorInput::view(
        key,
        &ctx.inspector,
        value,
        move |this, event, _, cx| match &id {
            ControlId::Property(address) => this.apply_color(address, event, cx),
            id @ ControlId::AnimationStop { .. } => this.apply_animation_stop_color(id, event, cx),
        },
        |picker| color_input(picker).into_any_element(),
    )
}

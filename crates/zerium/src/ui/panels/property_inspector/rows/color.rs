use gpui::{SharedString, div, prelude::*, px};

use crate::ui::{
    components::input::color::ColorInput,
    panels::{
        preview::color_input,
        property_inspector::{
            ControlId,
            control::ControlMeta,
            render::animation::animation_value_inputs,
            rows::{PropertyRow, RenderCtx, scalar_value_row},
        },
    },
};

pub(super) fn color_row(
    common: &ControlMeta,
    value: [f32; 4],
    label: Option<gpui::AnyElement>,
    ctx: &RenderCtx,
) -> PropertyRow {
    scalar_value_row(common, color_editor(common, value, ctx), label, ctx)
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
        move |this, event, _, cx| this.apply_color(&id, event, cx),
        |picker| color_input(picker).into_any_element(),
    )
}

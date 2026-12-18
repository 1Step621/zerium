use ::ui::{
    Disableable as _, Sizable as _,
    input::{InputState, NumberInput},
};
use gpui::{Entity, MouseButton, SharedString, div, prelude::*};
use zerium_core::project::ValueEditTarget;

use crate::ui::{
    components::input::number::{
        number_drag_hint, number_input_drag, number_input_view, value::NumericInputSpec,
    },
    panels::property_input::numeric_text,
    panels::property_inspector::{
        ControlId, PropertyInspector,
        control::ControlMeta,
        render::{
            animation::{animation_toggle, animation_value_inputs},
            binding::control_binding_button,
        },
        rows::{PropertyRow, RenderCtx},
    },
};

pub(super) fn number_row(
    common: &ControlMeta,
    value: f64,
    spec: &NumericInputSpec,
    label: Option<gpui::AnyElement>,
    ctx: &RenderCtx,
) -> PropertyRow {
    let select_inspector = ctx.inspector.clone();
    let select_target = common.target.clone();
    let content = div()
        .min_w_0()
        .flex()
        .items_center()
        .gap_1()
        .when(!common.is_bound(), |this| {
            this.child(
                div()
                    .id(SharedString::from(format!("{:?}", common.target)))
                    .min_w_0()
                    .flex()
                    .flex_1()
                    .when(!common.animation.is_read_only(), |this| {
                        this.on_mouse_down(MouseButton::Left, move |_, _, cx| {
                            select_inspector.update(cx, |inspector, cx| {
                                inspector.select_animation(&select_target, cx);
                            });
                        })
                    })
                    .child(number_editor(common, value, spec, ctx)),
            )
        })
        .when_some(animation_toggle(common, ctx), |this, button| {
            this.child(button)
        })
        .when_some(control_binding_button(common, ctx), |this, button| {
            this.child(button)
        })
        .when(common.animation.is_read_only(), |this| {
            this.text_color(ctx.colors.muted_foreground)
        });
    PropertyRow::new(label, content)
}

fn draggable_number_input(
    edit_target: ValueEditTarget,
    spec: &NumericInputSpec,
    input: &Entity<InputState>,
    disabled: bool,
    inspector: &Entity<PropertyInspector>,
) -> gpui::AnyElement {
    let value_input = NumberInput::new(input)
        .small()
        .min_w_0()
        .disabled(disabled)
        .suffix(div().text_sm().child(spec.suffix.clone()));

    let spec = spec.clone();
    let prepare_input = input.clone();
    number_input_drag(
        inspector,
        input,
        value_input,
        disabled,
        move |this, start_x, cx| {
            this.begin_number_drag(edit_target.clone(), &spec, &prepare_input, start_x, cx)
        },
        Some(number_drag_hint()),
    )
}

fn number_editor(
    common: &ControlMeta,
    value: f64,
    spec: &NumericInputSpec,
    ctx: &RenderCtx,
) -> gpui::AnyElement {
    let disabled = common.animation.is_read_only();
    let stops = common.animation.stops().iter().filter_map(|stop| {
        Some(number_field(
            ControlId::animation_stop(stop),
            numeric_text(stop.value())?,
            spec,
            ValueEditTarget::Animation(stop.clone()),
            disabled,
            ctx,
        ))
    });
    animation_value_inputs(stops, ctx.colors.muted_foreground).unwrap_or_else(|| {
        number_field(
            common.id(),
            spec.number.format(value),
            spec,
            ValueEditTarget::Property(common.target.clone()),
            disabled,
            ctx,
        )
    })
}

fn number_field(
    id: ControlId,
    value: String,
    spec: &NumericInputSpec,
    target: ValueEditTarget,
    disabled: bool,
    ctx: &RenderCtx,
) -> gpui::AnyElement {
    let key = SharedString::from(format!("input-{}-{id:?}", ctx.input_generation));
    let owner = ctx.inspector.clone();
    let spec = spec.clone();
    let edit_spec = spec.clone();
    number_input_view(
        key,
        &ctx.inspector,
        value,
        move |this, input, edit, window, cx| {
            this.edit_number(&id, &edit_spec, input, edit, window, cx)
        },
        move |input| draggable_number_input(target, &spec, input, disabled, &owner),
    )
}

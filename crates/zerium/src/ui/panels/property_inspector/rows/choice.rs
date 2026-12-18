use ::ui::{Sizable as _, switch::Switch};
use gpui::{Entity, SharedString, div, prelude::*};
use rust_i18n::t;
use zerium_core::{
    project::ScalarAddress,
    property::{EnumPropertyType, ScalarValue},
};

use crate::ui::{
    panels::property_input::enum_input,
    panels::property_inspector::{
        PropertyInspector,
        control::ControlMeta,
        render::binding::control_binding_button,
        rows::{PropertyRow, RenderCtx},
    },
};

pub(super) fn toggle_row(
    common: &ControlMeta,
    value: bool,
    label: Option<gpui::AnyElement>,
    ctx: &RenderCtx,
) -> PropertyRow {
    let is_bound = common.is_bound();
    let binding_button = control_binding_button(common, ctx);
    let switch = bool_switch(&common.target, value, &ctx.inspector);
    PropertyRow::new(
        label,
        div()
            .min_w_0()
            .flex()
            .items_center()
            .gap_2()
            .when(!is_bound, |this| this.child(switch))
            .when_some(binding_button, |this, button| this.child(button)),
    )
}

fn bool_switch(
    target: &ScalarAddress,
    value: bool,
    inspector: &Entity<PropertyInspector>,
) -> Switch {
    let checked = value;
    let inspector = inspector.clone();
    let target = target.clone();
    Switch::new(SharedString::from(format!("{target:?}")))
        .small()
        .checked(checked)
        .tooltip(if checked {
            t!("edit.turn_off")
        } else {
            t!("edit.turn_on")
        })
        .on_click(move |checked, _, cx| {
            inspector.update(cx, |inspector, cx| {
                let changed = inspector.set_scalar(&target, ScalarValue::Bool(*checked), cx);
                if changed {
                    cx.notify();
                }
            });
        })
}

pub(super) fn dropdown_row(
    common: &ControlMeta,
    current: u32,
    variants: &EnumPropertyType,
    label: Option<gpui::AnyElement>,
    ctx: &RenderCtx,
) -> PropertyRow {
    let bound = common.is_bound();
    let binding_button = control_binding_button(common, ctx);
    PropertyRow::new(
        label,
        div()
            .min_w_0()
            .flex()
            .items_center()
            .gap_1()
            .when(!bound, |row| {
                let inspector = ctx.inspector.clone();
                let target = common.target.clone();
                row.child(enum_input(
                    SharedString::from(format!("{target:?}")),
                    current,
                    variants,
                    move |value, cx| {
                        inspector.update(cx, |inspector, cx| {
                            if inspector.set_scalar(&target, ScalarValue::Enum(value), cx) {
                                cx.notify();
                            }
                        });
                    },
                ))
            })
            .when_some(binding_button, |row, button| row.child(button)),
    )
}

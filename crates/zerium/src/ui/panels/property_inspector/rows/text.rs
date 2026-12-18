use gpui::{SharedString, div, prelude::*};
use zerium_core::property::{ScalarValue, TextEditor};

use crate::ui::{
    panels::property_input::string_input,
    panels::property_inspector::{
        control::ControlMeta,
        render::binding::control_binding_button,
        rows::{PropertyRow, RenderCtx},
    },
};

pub(super) fn text_row(
    common: &ControlMeta,
    value: &str,
    editor: TextEditor,
    label: Option<gpui::AnyElement>,
    ctx: &RenderCtx,
) -> PropertyRow {
    let target = common.target.clone();
    let key = SharedString::from(format!("input-{}-{:?}", ctx.input_generation, common.id()));
    let inspector = ctx.inspector.clone();
    let font_target = target.clone();
    let input = string_input(
        key,
        &ctx.inspector,
        value,
        editor,
        move |this, input, event, window, cx| {
            this.apply_string_text(&target, input, event, window, cx)
        },
        move |font, cx| {
            inspector.update(cx, |inspector, cx| {
                if inspector.set_scalar(&font_target, ScalarValue::String(font), cx) {
                    cx.notify();
                }
            });
        },
    );
    let is_bound = common.is_bound();
    let binding_button = control_binding_button(common, ctx);
    PropertyRow::new(
        label,
        div()
            .min_w_0()
            .flex()
            .items_center()
            .gap_1()
            .when(!is_bound, |this| this.child(input))
            .when_some(binding_button, |this, button| this.child(button)),
    )
}

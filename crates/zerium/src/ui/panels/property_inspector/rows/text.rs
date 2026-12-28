use gpui::{SharedString, div, prelude::*};
use zerium_core::property::{ScalarValue, TextEditor};

use crate::ui::panels::{
    property_input::string_input,
    property_inspector::{
        ControlId,
        control::ControlMeta,
        render::animation::animation_value_inputs,
        rows::{PropertyRow, RenderCtx, scalar_value_row},
    },
};

pub(super) fn text_row(
    common: &ControlMeta,
    value: &str,
    editor: TextEditor,
    label: Option<gpui::AnyElement>,
    ctx: &RenderCtx,
) -> PropertyRow {
    let field = |id: ControlId, value: &str| {
        let key = SharedString::from(format!("input-{}-{id:?}", ctx.input_generation));
        let inspector = ctx.inspector.clone();
        let font_target = common.target.clone();
        string_input(
            key,
            &ctx.inspector,
            value,
            editor,
            move |this, input, event, window, cx| {
                this.apply_string_text(&id, input, event, window, cx)
            },
            move |font, cx| {
                inspector.update(cx, |inspector, cx| {
                    if inspector.set_scalar(&font_target, ScalarValue::String(font), cx) {
                        cx.notify();
                    }
                });
            },
        )
    };
    let input = if common.animation.is_read_only() {
        div()
            .truncate()
            .opacity(0.55)
            .child(value.to_owned())
            .into_any_element()
    } else {
        let stops = common.animation.stops().iter().filter_map(|stop| {
            Some(field(
                ControlId::animation_stop(stop),
                stop.value().as_path_data()?,
            ))
        });
        animation_value_inputs(stops, ctx.colors.muted_foreground)
            .unwrap_or_else(|| field(common.id(), value))
    };
    scalar_value_row(common, input, label, ctx)
}

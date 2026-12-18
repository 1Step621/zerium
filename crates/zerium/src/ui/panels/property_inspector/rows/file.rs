use std::path::Path;

use gpui::{SharedString, div, prelude::*};

use crate::{
    app::project::file_selection::FileTarget,
    ui::components::input::file::FilePickerOptions,
    ui::panels::property_input::file_picker,
    ui::panels::property_inspector::{
        control::ControlMeta,
        render::binding::control_binding_button,
        rows::{PropertyRow, RenderCtx},
    },
};

pub(super) fn file_row(
    common: &ControlMeta,
    path: Option<&Path>,
    directory: bool,
    description: Option<&str>,
    label: Option<gpui::AnyElement>,
    render: &RenderCtx<'_>,
) -> PropertyRow {
    let address = common.target.clone();
    PropertyRow::new(
        label,
        div()
            .min_w_0()
            .flex()
            .items_start()
            .gap_1()
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(file_picker(
                        &render.file_selection,
                        SharedString::from(format!("file-{:?}", common.id())),
                        FileTarget::Property(address),
                        FilePickerOptions {
                            path,
                            directory,
                            disabled: render.selecting_file || common.is_bound(),
                        },
                    ))
                    .when_some(description, |column, description| {
                        column.child(
                            div()
                                .text_xs()
                                .text_color(render.colors.muted_foreground)
                                .child(description.to_owned()),
                        )
                    }),
            )
            .when_some(control_binding_button(common, render), |row, button| {
                row.child(button)
            }),
    )
}

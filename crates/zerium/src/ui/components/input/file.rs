//! File-path selector with caller-owned selection and clearing behavior.
use std::path::Path;

use ::ui::{
    Disableable as _, IconName, Sizable as _,
    button::{Button, ButtonVariants as _},
};
use gpui::{App, Div, SharedString, Window, div, prelude::*};
use rust_i18n::t;

pub(crate) struct FilePickerOptions<'a> {
    pub(crate) path: Option<&'a Path>,
    pub(crate) directory: bool,
    pub(crate) disabled: bool,
}

pub(crate) fn file_picker(
    key: SharedString,
    options: FilePickerOptions<'_>,
    on_choose: impl Fn(&mut Window, &mut App) + 'static,
    on_clear: impl Fn(&mut Window, &mut App) + 'static,
) -> Div {
    let FilePickerOptions {
        path,
        directory,
        disabled,
    } = options;
    let choose_label = if directory {
        t!("inspector.choose_folder")
    } else {
        t!("inspector.choose_file")
    }
    .to_string();
    let label = path
        .map(|path| {
            path.file_name()
                .unwrap_or(path.as_os_str())
                .to_string_lossy()
                .into_owned()
        })
        .unwrap_or_else(|| choose_label.clone());
    div()
        .w_full()
        .min_w_0()
        .flex()
        .items_center()
        .gap_1()
        .child(
            div().min_w_0().flex_1().child(
                Button::new(SharedString::from(format!("select-{key}")))
                    .small()
                    .compact()
                    .w_full()
                    .min_w_0()
                    .overflow_hidden()
                    .child(div().min_w_0().truncate().child(label))
                    .disabled(disabled)
                    .tooltip(choose_label)
                    .when_some(path, |button, path| {
                        button.tooltip(path.display().to_string())
                    })
                    .on_click(move |_, window, cx| {
                        on_choose(window, cx);
                    }),
            ),
        )
        .when(path.is_some(), |row| {
            row.child(
                div().flex_none().child(
                    Button::new(SharedString::from(format!("clear-{key}")))
                        .small()
                        .compact()
                        .ghost()
                        .icon(IconName::Xmark)
                        .tooltip(t!("inspector.clear_file").to_string())
                        .disabled(disabled)
                        .on_click(move |_, window, cx| on_clear(window, cx)),
                ),
            )
        })
}

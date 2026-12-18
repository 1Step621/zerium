use crate::app::project::TimelineEditorEntityExt as _;
mod export;
mod settings;

use ::ui::{
    ContextModal as _, StyledExt as _,
    button::{Button, ButtonVariants as _},
    modal::{Modal, ModalButtonProps},
};
use gpui::{App, Entity, Window, div, prelude::*};
use rust_i18n::t;
use zerium_core::project::TimelineEditor;

use self::{export::ExportSettingsForm, settings::ProjectSettingsInputs};
use crate::{
    app::transport::TransportController,
    ui::{
        components::form::{form_body, form_dialog, form_row, form_section},
        workspace::notifications::UiNotifications,
    },
};

pub(crate) fn open_settings(
    editor: &Entity<TimelineEditor>,
    transport: &Entity<TransportController>,
    notifications: &Entity<UiNotifications>,
    window: &mut Window,
    cx: &mut App,
) {
    let (resolution, frame_rate, beat_guide, export_settings) = {
        let editor = editor.read(cx);
        (
            editor.resolution(),
            editor.frame_rate(),
            editor.beat_guide(),
            editor.export_settings().clone(),
        )
    };
    let inputs = ProjectSettingsInputs::new(resolution, frame_rate, beat_guide, window, cx);
    let export_form = cx.new(|cx| ExportSettingsForm::new(export_settings, window, cx));
    let editor = editor.clone();
    let transport = transport.clone();
    let notifications = notifications.clone();
    window.open_modal(cx, move |modal: Modal, window, _| {
        let confirm_inputs = inputs.clone();
        let confirm_export = export_form.clone();
        let editor = editor.clone();
        let transport = transport.clone();
        let notifications = notifications.clone();
        form_dialog(
            modal,
            t!("project.settings").to_string(),
            crate::ui::theme::FONT_FAMILY,
            window,
        )
        .width(gpui::px(560.))
        .button_props(
            ModalButtonProps::default()
                .ok_text(t!("project.apply").to_string())
                .cancel_text(t!("common.cancel").to_string()),
        )
        .on_ok(move |_, _, cx| {
            let result =
                confirm_inputs
                    .values(cx)
                    .and_then(|(resolution, frame_rate, beat_guide)| {
                        let export_settings = confirm_export.read(cx).settings(cx)?;
                        editor
                            .try_update_if_changed(cx, |editor| {
                                editor.update_project_settings(
                                    resolution,
                                    frame_rate,
                                    beat_guide,
                                    export_settings,
                                )
                            })
                            .map_err(|error| error.to_string())
                    });
            match result {
                Ok(_) => {
                    transport.update(cx, |transport, cx| transport.stop(cx));
                    true
                }
                Err(error) => {
                    notifications.update(cx, |notifications, cx| notifications.push(error, cx));
                    false
                }
            }
        })
        .child(
            form_body()
                .child(
                    form_section(t!("project.video").to_string())
                        .child(form_row(
                            t!("project.width").to_string(),
                            inputs.width.clone(),
                        ))
                        .child(form_row(
                            t!("project.height").to_string(),
                            inputs.height.clone(),
                        ))
                        .child(form_row(
                            t!("project.frame_rate").to_string(),
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(div().flex_1().child(inputs.frame_rate_numerator.clone()))
                                .child(div().flex_none().child("/"))
                                .child(div().flex_1().child(inputs.frame_rate_denominator.clone())),
                        )),
                )
                .child(
                    form_section(t!("project.timeline").to_string())
                        .child(form_row(t!("project.bpm").to_string(), inputs.bpm.clone()))
                        .child(form_row(
                            t!("project.beat_offset").to_string(),
                            inputs.beat_offset.clone(),
                        )),
                )
                .child(form_section(t!("export.title").to_string()).child(export_form.clone())),
        )
    });
}

pub(crate) fn confirm_discard(
    window: &mut Window,
    cx: &mut App,
    on_confirm: impl Fn(&mut Window, &mut App) + 'static,
) {
    let on_confirm = std::rc::Rc::new(on_confirm);
    window.open_modal(cx, move |modal: Modal, _, _| {
        let on_confirm = on_confirm.clone();
        unsaved_dialog(modal, t!("project.discard").to_string())
            .on_ok(move |_, window, cx| {
                on_confirm(window, cx);
                true
            })
            .child(t!("project.discard_prompt").to_string())
    });
}

pub(crate) fn confirm_exit(
    window: &mut Window,
    cx: &mut App,
    save_and_exit: impl Fn(&mut Window, &mut App) + 'static,
) {
    let save_and_exit = std::rc::Rc::new(save_and_exit);
    window.open_modal(cx, move |modal: Modal, _, _| {
        let save_and_exit = save_and_exit.clone();
        unsaved_dialog(modal, t!("project.save_exit").to_string())
            .width(gpui::px(520.))
            .on_ok(move |_, window, cx| {
                save_and_exit(window, cx);
                true
            })
            .footer(|ok, cancel, window, cx| {
                vec![
                    div()
                        .w_full()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .child(
                            Button::new("discard-exit")
                                .text()
                                .h_8()
                                .label(t!("project.discard_exit").to_string())
                                .on_click(|_, window, cx| {
                                    window.close_modal(cx);
                                    window.defer(cx, |window, _| window.remove_window());
                                }),
                        )
                        .child(
                            div()
                                .flex()
                                .gap_2()
                                .child(cancel(window, cx))
                                .child(ok(window, cx)),
                        ),
                ]
            })
            .child(t!("project.exit_prompt").to_string())
    });
}

fn unsaved_dialog(modal: Modal, button: String) -> Modal {
    modal
        .title(
            div()
                .font_family(crate::ui::theme::FONT_FAMILY)
                .font_normal()
                .child(t!("project.unsaved_changes").to_string()),
        )
        .confirm()
        .button_props(
            ModalButtonProps::default()
                .ok_text(button)
                .cancel_text(t!("common.cancel").to_string()),
        )
}

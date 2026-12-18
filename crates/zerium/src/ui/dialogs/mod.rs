//! Application dialogs and their interaction state.
pub(crate) mod about;
pub(crate) mod config;
pub(crate) mod export;
pub(crate) mod project;
pub(crate) mod scene_library;
pub(crate) mod support;

use crate::{
    app::storage::config::{AppConfig, ConfigStore},
    ui::components::form::form_dialog,
};
use ::ui::{
    ContextModal as _,
    modal::{Modal, ModalButtonProps},
    notification::Notification,
};
use gpui::{App, AppContext as _, Entity, Render, Window, prelude::*};
use rust_i18n::t;

fn open_settings<T: Render>(
    window: &mut Window,
    cx: &mut App,
    title: String,
    load: fn(&AppConfig) -> T,
    save: fn(&Entity<T>, &mut Window, &mut App) -> std::io::Result<()>,
) {
    if window.has_active_modal(cx) {
        return;
    }
    let draft = match ConfigStore::read(cx) {
        Ok(config) => load(config),
        Err(error) => {
            log::warn!("Could not open settings: {error}");
            window.push_notification(
                Notification::error(
                    t!("settings.load_failed", error = error.to_string()).to_string(),
                ),
                cx,
            );
            return;
        }
    };
    let settings = cx.new(|_| draft);
    window.open_modal(cx, move |modal: Modal, window, _| {
        let confirm_settings = settings.clone();
        form_dialog(modal, title.clone(), crate::ui::theme::FONT_FAMILY, window)
            .button_props(
                ModalButtonProps::default()
                    .ok_text(t!("menu.save").to_string())
                    .cancel_text(t!("common.close").to_string()),
            )
            .on_ok(move |_, window, cx| {
                if let Err(error) = save(&confirm_settings, window, cx) {
                    log::warn!("Could not save settings: {error}");
                    window.push_notification(
                        Notification::error(
                            t!("settings.save_failed", error = error.to_string()).to_string(),
                        ),
                        cx,
                    );
                }
                false
            })
            .child(settings.clone())
    });
}

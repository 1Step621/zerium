use ::ui::{
    ContextModal as _, Selectable as _, Sizable as _, ThemeMode, button::Button,
    notification::Notification, switch::Switch,
};
use gpui::{App, Context, Render, Window, div, prelude::*};
use rust_i18n::t;

use crate::{
    app::storage::config::{AccentColor, ConfigStore},
    ui::components::{
        form::{form_fields, form_row},
        input::choice::choice_menu,
    },
};

fn accent_color_label(value: AccentColor) -> String {
    match value {
        AccentColor::Orange => t!("settings.accent_orange"),
        AccentColor::Teal => t!("settings.accent_teal"),
        AccentColor::Red => t!("settings.accent_red"),
        AccentColor::Pink => t!("settings.accent_pink"),
        AccentColor::Purple => t!("settings.accent_purple"),
        AccentColor::Yellow => t!("settings.accent_yellow"),
    }
    .to_string()
}

#[derive(Clone)]
struct ConfigSettings {
    language: Option<String>,
    theme_mode: Option<ThemeMode>,
    accent_color: Option<AccentColor>,
    show_support_reminder: Option<bool>,
}

pub(crate) fn open(window: &mut Window, cx: &mut App) {
    super::open_settings(
        window,
        cx,
        t!("settings.title").to_string(),
        |config| ConfigSettings {
            language: config.language.clone(),
            theme_mode: config.theme_mode,
            accent_color: config.accent_color,
            show_support_reminder: config.show_support_reminder,
        },
        |settings, window, cx| {
            let draft = settings.read(cx).clone();
            let language_changed = ConfigStore::update(cx, |config| {
                let changed = config.language != draft.language;
                config.language = draft.language;
                config.theme_mode = draft.theme_mode;
                config.accent_color = draft.accent_color;
                config.show_support_reminder = draft.show_support_reminder;
                changed
            })?;
            crate::ui::theme::apply(cx);
            let message = if language_changed {
                t!("settings.saved_restart")
            } else {
                t!("settings.saved")
            };
            window.push_notification(Notification::success(message.to_string()), cx);
            Ok(())
        },
    );
}

impl Render for ConfigSettings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut languages = vec![
            (t!("settings.system_language").to_string(), None),
            (t!("app.japanese").to_string(), Some("ja-JP".to_owned())),
            (t!("english").to_string(), Some("en-US".to_owned())),
            (t!("app.chinese").to_string(), Some("zh-CN".to_owned())),
            (t!("app.russian").to_string(), Some("ru-RU".to_owned())),
        ];
        let language = self
            .language
            .as_deref()
            .map(str::trim)
            .filter(|language| !language.is_empty())
            .map(|language| language.replace('_', "-"));
        let selected_index = languages
            .iter()
            .position(|(_, value)| match (value.as_deref(), language.as_deref()) {
                (Some(value), Some(language)) => value.eq_ignore_ascii_case(language),
                (None, None) => true,
                _ => false,
            })
            .unwrap_or_else(|| {
                languages.push((language.clone().unwrap_or_default(), self.language.clone()));
                languages.len() - 1
            });
        let theme_mode = self.theme_mode.unwrap_or(ThemeMode::Dark);
        let accent = self.accent_color.unwrap_or_default();

        form_fields()
            .child(form_row(
                t!("settings.theme_mode").to_string(),
                div().flex().gap_1().children(
                    [
                        (ThemeMode::Dark, t!("settings.dark")),
                        (ThemeMode::Light, t!("settings.light")),
                    ]
                    .into_iter()
                    .enumerate()
                    .map(|(index, (mode, label))| {
                        Button::new(("settings-theme", index))
                            .small()
                            .outline()
                            .selected(mode == theme_mode)
                            .label(label.to_string())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.theme_mode = Some(mode);
                                cx.notify();
                            }))
                    }),
                ),
            ))
            .child(form_row(
                t!("settings.accent_color").to_string(),
                choice_menu(
                    Button::new("settings-accent")
                        .outline()
                        .label(accent_color_label(accent)),
                    Some(accent),
                    AccentColor::ALL
                        .into_iter()
                        .map(|choice| (choice, accent_color_label(choice))),
                    cx.listener(|this, choice: &AccentColor, _, cx| {
                        this.accent_color = Some(*choice);
                        cx.notify();
                    }),
                ),
            ))
            .child(form_row(
                t!("settings.language").to_string(),
                choice_menu(
                    Button::new("settings-language")
                        .outline()
                        .label(languages[selected_index].0.clone()),
                    Some(languages[selected_index].1.clone()),
                    languages
                        .into_iter()
                        .map(|(label, language)| (language, label)),
                    cx.listener(|this, language: &Option<String>, _, cx| {
                        this.language = language.clone();
                        cx.notify();
                    }),
                ),
            ))
            .child(form_row(
                t!("settings.show_support_reminder").to_string(),
                Switch::new("settings-support-reminder")
                    .small()
                    .checked(self.show_support_reminder.unwrap_or(true))
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.show_support_reminder = Some(*checked);
                        cx.notify();
                    })),
            ))
    }
}

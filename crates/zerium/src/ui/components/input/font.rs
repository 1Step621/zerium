use std::rc::Rc;

use ::ui::{Sizable as _, button::Button, popover::Popover};
use gpui::{App, SharedString, Window, prelude::*};
use rust_i18n::t;

use crate::ui::components::search_picker::{SearchPicker, SearchPickerEntry};

pub(crate) fn font_picker(
    id: SharedString,
    value: &str,
    on_select: impl Fn(String, &mut Window, &mut App) + 'static,
) -> gpui::AnyElement {
    let label = if value.is_empty() {
        t!("rows.choose_font").to_string()
    } else {
        value.to_owned()
    };
    let mut trigger = Button::new(SharedString::from(format!("{id}-trigger")))
        .small()
        .outline()
        .w_full()
        .label(label)
        .dropdown_caret(true);
    let trigger_style = trigger.style().clone();
    let on_select = Rc::new(on_select);
    Popover::new(id)
        .trigger_style(trigger_style)
        .trigger(trigger)
        .content(move |window, cx| {
            let mut names = cx.text_system().all_font_names();
            names.sort_unstable();
            names.dedup();
            let entries = names
                .into_iter()
                .map(|font| SearchPickerEntry::new(font.clone(), "", font))
                .collect();
            let on_select = on_select.clone();
            cx.new(|cx| {
                SearchPicker::new(
                    entries,
                    t!("rows.search_font").to_string(),
                    t!("app.no_matching_candidates").to_string(),
                    move |font, window, cx| on_select(font, window, cx),
                    window,
                    cx,
                )
            })
        })
        .into_any_element()
}

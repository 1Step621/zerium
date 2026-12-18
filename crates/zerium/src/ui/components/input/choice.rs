//! Choice menu with shared layout and caller-owned selection behavior.
use std::rc::Rc;

use ::ui::{
    Sizable as _,
    button::Button,
    menu::{PopupMenu, PopupMenuItem, popup_menu::PopupMenuExt as _},
    popover::Popover,
};
use gpui::{App, Window, px};

pub(crate) fn choice_menu<Choice: Clone + PartialEq + 'static>(
    button: Button,
    selected: Option<Choice>,
    choices: impl IntoIterator<Item = (Choice, String)>,
    on_select: impl Fn(&Choice, &mut Window, &mut App) + 'static,
) -> Popover<PopupMenu> {
    let choices = choices.into_iter().collect::<Vec<_>>();
    let on_select = Rc::new(on_select);
    button
        .small()
        .compact()
        .dropdown_caret(true)
        .popup_menu(move |menu, window, _| {
            let max_height = (window.viewport_size().height - px(16.)).min(px(320.));
            choices.iter().fold(
                menu.max_h(max_height).scrollable(),
                |menu, (choice, label)| {
                    let on_select = on_select.clone();
                    let checked = selected.as_ref() == Some(choice);
                    let choice = choice.clone();
                    menu.item(
                        PopupMenuItem::new(label.clone())
                            .checked(checked)
                            .on_click(move |_, window, cx| on_select(&choice, window, cx)),
                    )
                },
            )
        })
}

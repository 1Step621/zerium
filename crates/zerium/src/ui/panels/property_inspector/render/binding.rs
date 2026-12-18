use ::ui::{
    IconName, Sizable as _,
    button::{Button, ButtonVariants as _},
    menu::{PopupMenuItem, popup_menu::PopupMenuExt as _},
};
use gpui::{SharedString, prelude::*};
use rust_i18n::t;

use crate::ui::panels::property_inspector::{
    control::{BindingState, ControlMeta},
    rows::RenderCtx,
};

pub(crate) fn control_binding_button(
    common: &ControlMeta,
    ctx: &RenderCtx,
) -> Option<gpui::AnyElement> {
    let binding = common.binding.as_ref()?;
    let target = common.target.clone();
    let inspector = ctx.inspector.clone();
    let context = ctx.edit_context;
    let button = Button::new(SharedString::from(format!("bind-{target:?}")))
        .small()
        .compact()
        .ghost()
        .icon(IconName::Link)
        .tooltip(t!("rows.bind_tooltip").to_string());

    let bound = common.is_bound();
    let (button, entries) = match binding {
        BindingState::Connected { variable_id, label } => (
            button.label(label.clone()),
            vec![(variable_id.clone(), t!("rows.unbind").to_string())],
        ),
        BindingState::Available(variables) => (button, variables.clone()),
    };
    Some(
        button
            .popup_menu(move |mut menu, _, _| {
                for (variable_id, label) in &entries {
                    let inspector = inspector.clone();
                    let variable_id = variable_id.clone();
                    let target = target.clone();
                    menu =
                        menu.item(PopupMenuItem::new(label.clone()).on_click(move |_, _, cx| {
                            inspector.update(cx, |inspector, cx| {
                                if !context.is_current(inspector.editor.read(cx)) {
                                    return;
                                }
                                inspector.toggle_scene_binding(&variable_id, &target, bound, cx);
                            });
                        }));
                }
                menu
            })
            .into_any_element(),
    )
}

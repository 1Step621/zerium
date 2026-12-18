use ::ui::{
    Disableable as _, IconName, Sizable as _,
    button::{Button, ButtonVariants as _},
};
use gpui::{SharedString, div, prelude::*, px};
use rust_i18n::t;
use zerium_core::project::ArrayEdit;

use crate::ui::panels::property_inspector::{
    control::{ArrayControl, ScalarControl, ScalarInput},
    render::animation::{
        AnimationLabelWidth, animation_container_label, animation_label_base,
        control_contains_focused_animation,
    },
    rows::{
        PropertyRow, RenderCtx, property_grid, scalar_component_row, scalar_full_row, scalar_row,
    },
};

fn array_edit_button(
    group: &ArrayControl,
    disabled: bool,
    edit: ArrayEdit,
    ctx: &RenderCtx,
) -> Button {
    let (index, suffix, icon, tooltip) = match edit {
        ArrayEdit::Move { from, to } if to < from => (
            from,
            "up",
            IconName::ChevronUp,
            t!("rows.move_up").to_string(),
        ),
        ArrayEdit::Move { from, .. } => (
            from,
            "down",
            IconName::ChevronDown,
            t!("rows.move_down").to_string(),
        ),
        ArrayEdit::Remove(index) => (
            index,
            "remove",
            IconName::Delete,
            t!("rows.remove").to_string(),
        ),
        ArrayEdit::Push => unreachable!("the add control has its own label"),
    };
    let inspector = ctx.inspector.clone();
    let address = group.target.clone();
    let layout_revision = ctx.property_layout_revision;
    Button::new(SharedString::from(format!(
        "array-{address:?}-{index}-{suffix}"
    )))
    .small()
    .compact()
    .ghost()
    .icon(icon)
    .tooltip(tooltip)
    .disabled(disabled)
    .on_click(move |_, _, cx| {
        inspector.update(cx, |inspector, cx| {
            inspector.edit_array(&address, edit, layout_revision, cx)
        });
    })
}

pub(super) fn elements_section(group: &ArrayControl, ctx: &RenderCtx) -> PropertyRow {
    let rows_are_tuples = group.tuple_elements;
    let mut rows = div().w_full().min_w_0().flex().flex_col().gap_1();
    for (element_index, row) in group.rows.iter().enumerate() {
        let row_controls = row.as_slice();
        let mut value_rows = if rows_are_tuples {
            property_grid().gap_x_2()
        } else {
            div().min_w_0().flex_1().flex().flex_col().gap_1()
        };
        for control in row_controls {
            if rows_are_tuples {
                let row = scalar_component_row(control, ctx);
                value_rows = value_rows.children(row.into_cells());
            } else {
                value_rows = value_rows.child(element_scalar(control, ctx));
            }
        }

        let move_up_button = array_edit_button(
            group,
            element_index == 0,
            ArrayEdit::Move {
                from: element_index,
                to: element_index.saturating_sub(1),
            },
            ctx,
        );
        let move_down_button = array_edit_button(
            group,
            element_index + 1 == group.rows.len(),
            ArrayEdit::Move {
                from: element_index,
                to: element_index + 1,
            },
            ctx,
        );
        let remove_button = array_edit_button(
            group,
            group.rows.len() <= *group.length.start(),
            ArrayEdit::Remove(element_index),
            ctx,
        );
        let structure_buttons = div()
            .flex_none()
            .flex()
            .items_center()
            .gap_1()
            .child(move_up_button)
            .child(move_down_button)
            .child(remove_button);
        let row = if rows_are_tuples {
            div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_1()
                .pb_2()
                .when(element_index > 0, |this| {
                    this.pt_2().border_t_1().border_color(ctx.colors.border)
                })
                .child(
                    div()
                        .w_full()
                        .h(px(24.))
                        .flex()
                        .items_center()
                        .child(animation_container_label(
                            t!("rows.element", index = element_index + 1).to_string(),
                            row_controls,
                            ctx,
                            AnimationLabelWidth::Fill,
                            format!("array-label-{:?}-{element_index}", group.target).into(),
                        ))
                        .child(structure_buttons),
                )
                .child(value_rows)
        } else {
            div()
                .w_full()
                .min_w_0()
                .flex()
                .items_center()
                .gap_1()
                .child(value_rows)
                .child(structure_buttons)
        };
        rows = rows.child(row);
    }

    let add_disabled = group.rows.len() >= *group.length.end();
    let inspector = ctx.inspector.clone();
    let revision = ctx.property_layout_revision;
    let add_address = group.target.clone();
    let add_control = Button::new(SharedString::from(format!("array-{:?}-add", group.target)))
        .small()
        .w_full()
        .label(t!("rows.add_element", label = group.label.as_str()).to_string())
        .disabled(add_disabled)
        .on_click(move |_, _, cx| {
            inspector.update(cx, |inspector, cx| {
                inspector.edit_array(&add_address, ArrayEdit::Push, revision, cx)
            });
        });

    PropertyRow::new(
        div()
            .self_start()
            .child(
                animation_label_base(
                    group.label.clone().into(),
                    AnimationLabelWidth::Content,
                    group
                        .rows
                        .iter()
                        .flatten()
                        .any(|control| control_contains_focused_animation(control, ctx)),
                    ctx,
                )
                .id(SharedString::from(format!(
                    "group-label-{:?}",
                    group.target
                ))),
            )
            .into_any_element(),
        div()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_1()
            .child(rows)
            .child(div().pt_1().child(add_control)),
    )
}

/// Plain numbers fill the element row.
fn element_scalar(control: &ScalarControl, ctx: &RenderCtx) -> gpui::AnyElement {
    match &control.input {
        ScalarInput::Number { .. } => scalar_row(control, None, ctx)
            .content
            .w_full()
            .into_any_element(),
        ScalarInput::File { .. } => scalar_component_row(control, ctx).into_any_element(),
        _ => scalar_full_row(control, ctx).into_any_element(),
    }
}

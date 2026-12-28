//! Property rows grouped by the value being edited.
use ::ui::ThemeColor;
use gpui::{Div, Entity, MouseButton, div, prelude::*};
use rust_i18n::t;
use zerium_core::project::{EditContext, ItemId, ScalarAddress, TimelineEditor};

use crate::{
    app::project::file_selection::FileSelectionController,
    ui::panels::{
        property_inspector::{
            PropertyInspector,
            control::{ControlMeta, PropertyControl, ScalarControl, ScalarInput},
            render::animation::{
                AnimationLabelWidth, animation_container_label, animation_property_label,
                animation_scalar_label, animation_toggle,
            },
        },
        selection::InspectorSelection,
    },
};

mod array;
mod choice;
mod color;
mod file;
mod number;
mod text;

use self::{
    array::elements_section,
    choice::{dropdown_row, toggle_row},
    color::color_row,
    file::file_row,
    number::number_row,
    text::text_row,
};

pub(super) struct RenderCtx<'a> {
    pub(super) colors: ThemeColor,
    pub(super) editor: &'a Entity<TimelineEditor>,
    pub(super) inspector_selection: &'a Entity<InspectorSelection>,
    pub(super) animation_address: Option<ScalarAddress>,
    pub(super) inspector: Entity<PropertyInspector>,
    pub(super) edit_context: EditContext,
    pub(super) input_generation: u64,
    pub(super) property_layout_revision: u64,
    pub(super) item_id: ItemId,
    pub(super) selecting_file: bool,
    pub(super) file_selection: Entity<FileSelectionController>,
}

fn scalar_value_row(
    common: &ControlMeta,
    value: gpui::AnyElement,
    label: Option<gpui::AnyElement>,
    ctx: &RenderCtx,
) -> PropertyRow {
    use super::render::binding::control_binding_button;
    let is_bound = common.is_bound();
    let binding_button = control_binding_button(common, ctx);
    let animation_button = animation_toggle(common, ctx);
    let select_inspector = ctx.inspector.clone();
    let select_target = common.target.clone();
    PropertyRow::new(
        label,
        div()
            .min_w_0()
            .flex()
            .items_center()
            .gap_1()
            .when(!is_bound, |this| {
                this.child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .when(
                            common.animation.is_enabled() && !common.animation.is_read_only(),
                            |this| {
                                this.on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                    select_inspector.update(cx, |inspector, cx| {
                                        inspector.select_animation(&select_target, cx);
                                    });
                                })
                            },
                        )
                        .child(value),
                )
            })
            .when_some(animation_button, |this, button| this.child(button))
            .when_some(binding_button, |this, button| this.child(button)),
    )
}

struct PropertyRow {
    label: Option<gpui::AnyElement>,
    content: Div,
}

impl PropertyRow {
    fn new(label: impl Into<Option<gpui::AnyElement>>, content: Div) -> Self {
        Self {
            label: label.into(),
            content,
        }
    }

    fn into_cells(self) -> Vec<gpui::AnyElement> {
        let content = self.content.min_w_0().w_full();
        match self.label {
            Some(label) => vec![label, content.into_any_element()],
            None => vec![content.col_span_full().into_any_element()],
        }
    }
}

impl IntoElement for PropertyRow {
    type Element = Div;

    fn into_element(self) -> Div {
        property_grid().children(self.into_cells())
    }
}

pub(super) fn property_rows(controls: &[PropertyControl], ctx: &RenderCtx) -> Div {
    let mut grid = property_grid();
    for control in controls {
        let row = match control {
            PropertyControl::Scalar(scalar) => scalar_full_row(scalar, ctx),
            PropertyControl::Tuple {
                label_id,
                label,
                children,
            } => group_box(label_id, label, children, ctx),
            PropertyControl::Array(array) => elements_section(array, ctx),
        };
        grid = grid.children(row.into_cells());
    }
    grid
}

fn property_grid() -> Div {
    div()
        .grid()
        .grid_template_columns([
            gpui::GridTrackSize::FitContent(gpui::relative(0.3)),
            gpui::GridTrackSize::Fraction(1.),
        ])
        .min_w_0()
        .w_full()
        .items_start()
        .gap_x_3()
        .gap_y_1()
}

/// Full labeled row for a top-level scalar: item/effect properties,
/// scalar rows, and scene argument values.
fn scalar_full_row(control: &ScalarControl, ctx: &RenderCtx) -> PropertyRow {
    let common = &control.meta;
    let label = Some(animation_property_label(common.label.clone(), common, ctx));
    let mut row = scalar_row(control, label, ctx);
    if let ScalarInput::Number {
        applied_value: Some(value),
        ..
    } = &control.input
    {
        row.content = div()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_1()
            .child(row.content)
            .child(
                div()
                    .text_sm()
                    .text_color(ctx.colors.muted_foreground)
                    .child(t!("args.applied_value", value = value).to_string()),
            );
    }
    row
}

fn scalar_component_row(control: &ScalarControl, ctx: &RenderCtx) -> PropertyRow {
    scalar_row(control, animation_scalar_label(&control.meta, ctx), ctx)
}

fn scalar_row(
    control: &ScalarControl,
    label: Option<gpui::AnyElement>,
    ctx: &RenderCtx,
) -> PropertyRow {
    let common = &control.meta;
    match &control.input {
        ScalarInput::Number { value, spec, .. } => number_row(common, *value, spec, label, ctx),
        ScalarInput::Text { value, editor } => text_row(common, value, *editor, label, ctx),
        ScalarInput::Bool(value) => toggle_row(common, *value, label, ctx),
        ScalarInput::Choice { value, variants } => {
            dropdown_row(common, *value, variants, label, ctx)
        }
        ScalarInput::Color(value) => color_row(common, *value, label, ctx),
        ScalarInput::File {
            path,
            directory,
            description,
        } => file_row(
            common,
            path.as_deref(),
            *directory,
            description.as_deref(),
            label,
            ctx,
        ),
    }
}

/// Grouped tuple rendering: one property label with per-scalar rows.
/// A lone child renders as a plain full row, matching single scalars.
fn group_box(
    label_id: &str,
    label: &str,
    children: &[ScalarControl],
    ctx: &RenderCtx,
) -> PropertyRow {
    if let [child] = children {
        return scalar_full_row(child, ctx);
    }
    let mut grid = property_grid().gap_x_2();
    for child in children {
        grid = grid.children(scalar_component_row(child, ctx).into_cells());
    }
    PropertyRow::new(
        div()
            .self_start()
            .child(animation_container_label(
                label.to_owned(),
                children,
                ctx,
                AnimationLabelWidth::Content,
                label_id.to_owned().into(),
            ))
            .into_any_element(),
        grid,
    )
}

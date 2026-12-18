use gpui::{ClickEvent, Context, ElementId, MouseButton, div, prelude::*, px};
use zerium_core::{
    project::{ResizeEdge, ResizeMode, TimelineItem},
    time::Time,
};

use crate::{
    app::project::TimelineEditorEntityExt as _,
    ui::{
        components::operation_hints::{Hint, OperationHintExt as _},
        icon,
        panels::timeline::{
            Timeline, interaction::DragSource, item_label::item_label, render::LayerRenderState,
        },
    },
};

fn resize_hints() -> Vec<Hint> {
    vec![
        Hint::gesture(
            rust_i18n::t!("hints.drag").to_string(),
            rust_i18n::t!("hints.stretch").to_string(),
            gpui::Modifiers::shift(),
        ),
        Hint::gesture(
            rust_i18n::t!("hints.drag").to_string(),
            rust_i18n::t!("hints.no_snap").to_string(),
            gpui::Modifiers::alt(),
        ),
    ]
}

pub(crate) fn timeline_item(
    item: &TimelineItem,
    state: &LayerRenderState,
    clip_top: f32,
    clip_height: f32,
    visible_range: (Time, Time),
    cx: &Context<Timeline>,
) -> Option<gpui::AnyElement> {
    let item_start = Time::from_frame(item.start(), state.viewport.frame_rate());
    let item_end = Time::from_frame(item.end_exclusive(), state.viewport.frame_rate());
    let (visible_start, visible_end) = visible_range;

    if item_end <= visible_start || item_start >= visible_end {
        return None;
    }

    let item_id = item.id();
    let is_scene = item.scene_id().is_some();
    let editor = state.editor.read(cx);
    let item_label = item_label(editor, item)
        .unwrap_or_else(|| rust_i18n::t!("timeline.unknown_item").to_string());
    let item_hidden = item.is_hidden();
    let item_left = state.viewport.x_at_time(item_start);
    let item_width = (item.duration().get() as f64 * state.viewport.pixels_per_frame()) as f32;
    let is_selected = state.selected_item_ids.contains(&item_id);
    let source = DragSource::new(cx);
    let context = editor.edit_context();
    Some(
        div()
            .id((ElementId::from(item_id.get()), "timeline-item"))
            .absolute()
            .top(px(clip_top))
            .left(px(item_left))
            .h(px(clip_height))
            .w(px(item_width))
            .min_w_0()
            .max_w(px(item_width))
            .overflow_hidden()
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event, window, cx| {
                    this.begin_item_interaction(item_id, event, window, cx);
                }),
            )
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                if event.modifiers().shift {
                    this.editor
                        .update_if_changed(cx, |editor| editor.toggle_item_selection(item_id));
                } else {
                    this.editor
                        .update_if_changed(cx, |editor| editor.select(item_id));
                }
                this.seek_to_item_if_outside(item_id, cx);
                if is_scene && event.click_count() >= 2 {
                    this.stop_playback(cx);
                    this.editor
                        .update_if_changed(cx, |editor| editor.enter_scene(item_id));
                }
                cx.stop_propagation();
            }))
            .on_drag(source, |source, _, _, cx| source.preview(cx))
            .child(
                div()
                    .relative()
                    .size_full()
                    .flex()
                    .items_center()
                    .gap_1()
                    .overflow_hidden()
                    .rounded_sm()
                    .border_1()
                    .border_color(if is_selected {
                        state.colors.primary
                    } else {
                        state.colors.border
                    })
                    .bg(if is_selected {
                        state.colors.primary.opacity(0.24)
                    } else if item_hidden {
                        state.colors.accent.opacity(0.35)
                    } else {
                        state.colors.accent
                    })
                    .when(is_selected, |item| item.border_2())
                    .text_sm()
                    .text_color(if item_hidden {
                        state.colors.muted_foreground
                    } else {
                        state.colors.accent_foreground
                    })
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .flex()
                            .items_center()
                            .gap_1()
                            .ml(px((-item_left).max(0.)))
                            .pl_1()
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .when_some(item.schema(), |this, schema| {
                                this.child(
                                    icon(schema.icon())
                                        .size(px(14.))
                                        .text_color(state.colors.accent_foreground),
                                )
                            })
                            .child(item_label),
                    )
                    .children([ResizeEdge::Left, ResizeEdge::Right].map(|edge| {
                        let timeline = cx.entity().downgrade();
                        div()
                            .id((
                                ElementId::from(item_id.get()),
                                match edge {
                                    ResizeEdge::Left => "timeline-item-left-handle",
                                    ResizeEdge::Right => "timeline-item-right-handle",
                                },
                            ))
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .when(edge == ResizeEdge::Left, |handle| handle.left_0())
                            .when(edge == ResizeEdge::Right, |handle| handle.right_0())
                            .w(px(6.))
                            .cursor_col_resize()
                            .bg(state.colors.primary.opacity(0.35))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    this.prepare_item_drag(item_id, false, cx);
                                }),
                            )
                            .on_drag(source, move |source, _, window, cx| {
                                let mode = if window.modifiers().shift {
                                    ResizeMode::Stretch
                                } else {
                                    ResizeMode::Trim
                                };
                                let _ = timeline.update(cx, |this, cx| {
                                    if context.is_current(this.editor.read(cx)) {
                                        this.begin_resize_drag(item_id, edge, mode, cx);
                                    }
                                });
                                source.preview(cx)
                            })
                            .operation_hints(resize_hints())
                    })),
            )
            .operation_hints([
                Hint::gesture(
                    rust_i18n::t!("hints.click").to_string(),
                    rust_i18n::t!("hints.toggle_selection").to_string(),
                    gpui::Modifiers::shift(),
                ),
                Hint::gesture(
                    rust_i18n::t!("hints.drag").to_string(),
                    rust_i18n::t!("hints.duplicate_move").to_string(),
                    gpui::Modifiers::control(),
                ),
                Hint::gesture(
                    rust_i18n::t!("hints.drag").to_string(),
                    rust_i18n::t!("hints.constrain_axis").to_string(),
                    gpui::Modifiers::shift(),
                ),
                Hint::gesture(
                    rust_i18n::t!("hints.drag").to_string(),
                    rust_i18n::t!("hints.no_snap").to_string(),
                    gpui::Modifiers::alt(),
                ),
            ])
            .into_any_element(),
    )
}

use gpui::{ClickEvent, Context, ElementId, MouseButton, div, prelude::*, px};
use zerium_core::{
    plugin::ItemCategory,
    project::{ResizeEdge, ResizeMode, TimelineItem},
};

use crate::{
    app::project::TimelineEditorEntityExt as _,
    ui::{
        components::operation_hints::{Hint, OperationHintExt as _},
        icon,
        panels::timeline::{
            LAYER_HEIGHT, Timeline, interaction::DragSource, item_label::item_label,
            render::LayerRenderState,
        },
        theme::item_color,
        workspace::{ItemDrag, ItemOrigin},
    },
};

#[derive(Clone)]
pub(crate) struct ItemFace {
    label: gpui::SharedString,
    icon: Option<gpui::SharedString>,
    category: ItemCategory,
    hidden: bool,
}

impl ItemFace {
    pub(crate) const HOVER_GROUP: &'static str = "item-face";
    const EDGE_WIDTH: f32 = 6.;
    const INSET: f32 = (LAYER_HEIGHT * 0.1).max(3.);
    pub(crate) const HEIGHT: f32 = (LAYER_HEIGHT - Self::INSET * 2.).max(16.);

    pub(crate) fn new(editor: &zerium_core::project::TimelineEditor, item: &TimelineItem) -> Self {
        Self {
            label: item_label(editor, item)
                .unwrap_or_else(|| rust_i18n::t!("timeline.unknown_item").to_string())
                .into(),
            icon: item.schema().map(|schema| schema.icon().to_owned().into()),
            category: item
                .schema()
                .map_or(ItemCategory::Scene, |schema| schema.category()),
            hidden: item.is_hidden(),
        }
    }

    pub(crate) fn render(&self, colors: ::ui::ThemeColor) -> gpui::Div {
        self.render_face(colors, false, 0.)
    }

    fn render_face(
        &self,
        colors: ::ui::ThemeColor,
        is_selected: bool,
        item_left: f32,
    ) -> gpui::Div {
        let tint = item_color(self.category, colors.background);
        let foreground = if self.hidden {
            colors.muted_foreground
        } else {
            tint
        };
        let fill = if self.hidden {
            0.05
        } else if is_selected {
            0.22
        } else {
            0.13
        };
        div()
            .relative()
            .w_full()
            .h(px(Self::HEIGHT))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap_1()
            .overflow_hidden()
            .rounded_sm()
            .border_1()
            .border_color(if is_selected {
                tint
            } else {
                tint.opacity(if self.hidden { 0.16 } else { 0.4 })
            })
            .bg(colors.background.blend(tint.opacity(fill)))
            .group_hover(Self::HOVER_GROUP, |style| {
                style
                    .bg(colors.background.blend(tint.opacity(fill + 0.1)))
                    .border_color(if is_selected {
                        tint
                    } else {
                        tint.opacity(if self.hidden { 0.4 } else { 0.8 })
                    })
            })
            .when(is_selected, |item| item.border_2())
            .text_sm()
            .text_color(foreground)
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
                    .when_some(self.icon.clone(), |this, name| {
                        this.child(icon(&name).size(px(14.)).text_color(foreground))
                    })
                    .child(self.label.clone()),
            )
            .children([ResizeEdge::Left, ResizeEdge::Right].map(|edge| {
                edge_strip(edge, Self::EDGE_WIDTH).bg(tint.opacity(if self.hidden {
                    0.12
                } else {
                    0.35
                }))
            }))
    }
}

fn edge_strip(edge: ResizeEdge, width: f32) -> gpui::Div {
    div()
        .absolute()
        .top_0()
        .bottom_0()
        .when(edge == ResizeEdge::Left, |handle| handle.left_0())
        .when(edge == ResizeEdge::Right, |handle| handle.right_0())
        .w(px(width))
}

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
    cx: &Context<Timeline>,
) -> Option<gpui::AnyElement> {
    if state.detached_items.contains(&item.id()) {
        return None;
    }

    let item_id = item.id();
    let is_scene = item.scene_id().is_some();
    let editor = state.editor.read(cx);
    let face = ItemFace::new(editor, item);
    let item_left = state.viewport.x_at_frame(item.start());
    let item_width = (item.duration().get() as f64 * state.viewport.pixels_per_frame()) as f32;
    let is_selected = editor.is_item_selected(item_id);
    // Cover the outer border even before selection, and keep the middle of
    // short clips available for moving.
    let handle_width = (ItemFace::EDGE_WIDTH + 2.).min(item_width / 3.);
    let timeline = cx.entity();
    let context = editor.edit_context();
    Some(
        div()
            .id((ElementId::from(item_id.get()), "timeline-item"))
            .group(ItemFace::HOVER_GROUP)
            .absolute()
            .top_0()
            .bottom_0()
            .flex()
            .items_center()
            .left(px(item_left))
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
            .on_drag(
                ItemDrag::new(ItemOrigin::Timeline(cx.entity_id())),
                move |drag, offset, _, cx| {
                    let timeline = timeline.read(cx);
                    drag.preview(
                        timeline.editor.clone(),
                        timeline.moving_faces(cx),
                        offset,
                        cx,
                    )
                },
            )
            .child(face.render_face(state.colors, is_selected, item_left))
            .children([ResizeEdge::Left, ResizeEdge::Right].map(|edge| {
                let timeline = cx.entity().downgrade();
                edge_strip(edge, handle_width)
                    .id((
                        ElementId::from(item_id.get()),
                        match edge {
                            ResizeEdge::Left => "timeline-item-left-handle",
                            ResizeEdge::Right => "timeline-item-right-handle",
                        },
                    ))
                    .cursor_col_resize()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.prepare_item_drag(item_id, false, cx);
                        }),
                    )
                    .on_drag(DragSource::new(cx), move |source, _, window, cx| {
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
            }))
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

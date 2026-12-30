//! Floating pocket windows. Content and history belong to the project. Only
//! window placement and stacking order live in the workspace.
mod drag;
pub(crate) use drag::{ItemDrag, ItemOrigin};
use std::cell::Cell;

use ::ui::{
    ActiveTheme as _, ContextModal as _, IconName,
    menu::context_menu::ContextMenuExt as _,
    modal::{Modal, ModalButtonProps},
};
use gpui::{
    Context, DragMoveEvent, ElementId, Empty, MouseButton, Pixels, Point, Render, Window, div,
    point, prelude::*, px,
};
use rust_i18n::t;
use zerium_core::project::{PocketId, PocketTarget, TimelineEditor, TimelineItem};

use super::Workspace;
use crate::{
    app::project::TimelineEditorEntityExt as _,
    ui::{
        components::operation_hints::{Hint, OperationHintExt as _},
        panels::timeline::ItemFace,
    },
};

const WIDTH: f32 = 226.;
const PADDING: f32 = 5.;
const GAP: f32 = 4.;
const MAX_ROWS: usize = 7;

#[derive(Default)]
pub(super) struct PocketWindows(Vec<(PocketId, Point<Pixels>)>);

impl PocketWindows {
    fn raise(&mut self, id: PocketId, position: Point<Pixels>) {
        self.0.retain(|(other, _)| *other != id);
        self.0.push((id, position));
    }
}

#[derive(Clone)]
pub(super) struct PocketMove {
    id: PocketId,
    offset: Cell<Point<Pixels>>,
}

impl Render for PocketMove {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

fn pocket_height(count: usize) -> f32 {
    let rows = count.min(MAX_ROWS);
    2. * (PADDING + 1.) + rows as f32 * ItemFace::HEIGHT + rows.saturating_sub(1) as f32 * GAP
}

fn pocket_list() -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap(px(GAP))
        .min_h_0()
        .min_w_0()
        .flex_1()
}

fn pocket_frame(colors: ::ui::ThemeColor) -> gpui::Div {
    div()
        .overflow_hidden()
        .rounded_md()
        .shadow_md()
        .p(px(PADDING))
        .border_1()
        .border_color(colors.border)
        .bg(colors.background)
        .text_color(colors.foreground)
        .text_sm()
        .flex()
        .flex_col()
}

impl Workspace {
    pub(super) fn move_pocket(
        &mut self,
        event: &DragMoveEvent<PocketMove>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let drag = event.drag(cx);
        let position = event.event.position - drag.offset.get();
        self.pocket_windows.raise(drag.id, position);
        cx.notify();
    }

    fn confirm_delete_pocket(
        editor: gpui::Entity<TimelineEditor>,
        id: PocketId,
        window: &mut Window,
        cx: &mut gpui::App,
    ) {
        window.open_modal(cx, move |modal: Modal, _, _| {
            let editor = editor.clone();
            modal
                .title(t!("pocket.delete").to_string())
                .confirm()
                .button_props(
                    ModalButtonProps::default()
                        .ok_text(t!("common.delete").to_string())
                        .cancel_text(t!("common.cancel").to_string()),
                )
                .child(t!("pocket.confirm").to_string())
                .on_ok(move |_, _, cx| {
                    editor.update_if_changed(cx, |editor| editor.delete_pocket(id));
                    true
                })
        });
    }

    fn pocket_grip(
        id: PocketId,
        position: Point<Pixels>,
        colors: ::ui::ThemeColor,
    ) -> impl IntoElement {
        div()
            .id("pocket-grip")
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(3.))
            .w(px(16.))
            .ml(px(-PADDING))
            .flex_shrink_0()
            .cursor_grab()
            .rounded_sm()
            .hover(move |style| style.bg(colors.muted))
            .children((0..3).map(|_| {
                div().flex().gap(px(2.)).children((0..2).map(|_| {
                    div()
                        .size(px(2.))
                        .rounded_full()
                        .bg(colors.muted_foreground)
                }))
            }))
            .on_drag(
                PocketMove {
                    id,
                    offset: Cell::default(),
                },
                move |drag, _, window, cx| {
                    drag.offset.set(window.mouse_position() - position);
                    cx.new(|_| drag.clone())
                },
            )
    }

    pub(super) fn render_pockets(
        &mut self,
        window: &Window,
        cx: &Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        let editor_entity = &self.editor;
        let editor = editor_entity.read(cx);
        let pockets = editor.pockets();
        let windows = &mut self.pocket_windows.0;
        windows.retain(|(id, _)| pockets.iter().any(|p| p.id() == *id));
        let viewport = window.viewport_size();
        for (index, pocket) in pockets.iter().enumerate() {
            if windows.iter().all(|(id, _)| *id != pocket.id()) {
                let offset = px((index % 10) as f32 * 34.);
                windows.push((
                    pocket.id(),
                    point(viewport.width - px(WIDTH + 24.) - offset, px(58.) + offset),
                ));
            }
        }
        let colors = cx.theme().colors;
        windows
            .iter()
            .map(|&(id, position)| {
                let pocket = pockets
                    .iter()
                    .find(|p| p.id() == id)
                    .expect("active pocket");
                let count = pocket.items().len();
                let height = px(pocket_height(count)).min(viewport.height);
                let width = px(WIDTH).min(viewport.width);
                let position = point(
                    position.x.clamp(px(0.), viewport.width - width),
                    position.y.clamp(px(0.), viewport.height - height),
                );
                let rows = pocket
                    .items()
                    .map(|item| pocket_row(editor_entity, id, item, cx));
                let editor = editor_entity.clone();
                pocket_frame(colors)
                    .id(ElementId::from(id.get()))
                    .absolute()
                    .left(position.x)
                    .top(position.y)
                    .w(width)
                    .h(height)
                    .occlude()
                    .capture_any_mouse_down(cx.listener(
                        move |this, event: &gpui::MouseDownEvent, _, cx| {
                            if event.button == MouseButton::Left {
                                this.pocket_windows.raise(id, position);
                                cx.notify();
                            }
                        },
                    ))
                    .map(|element| Self::pocket_target(element, PocketTarget::Existing(id), cx))
                    .flex_row()
                    .context_menu(move |menu, _, _| {
                        let editor = editor.clone();
                        menu.menu_handler_with_icon(
                            t!("pocket.delete").to_string(),
                            IconName::Delete,
                            move |window, cx| {
                                Self::confirm_delete_pocket(editor.clone(), id, window, cx);
                            },
                        )
                    })
                    .child(Self::pocket_grip(id, position, colors))
                    .child(
                        pocket_list()
                            .id("pocket-entries")
                            .overflow_y_scroll()
                            .children(rows),
                    )
                    .into_any_element()
            })
            .collect()
    }
}

fn pocket_row(
    editor: &gpui::Entity<TimelineEditor>,
    pocket: PocketId,
    item: &TimelineItem,

    cx: &Context<Workspace>,
) -> impl IntoElement + use<> {
    let face = ItemFace::new(editor.read(cx), item);
    let drag = ItemDrag::new(ItemOrigin::Pocket {
        pocket,
        item: item.id(),
    });
    let editor = editor.clone();
    div()
        .id(ElementId::from(item.id().get()))
        .group(ItemFace::HOVER_GROUP)
        .cursor_grab()
        .flex_shrink_0()
        .child(face.render(cx.theme().colors))
        .on_drag(drag, move |drag, offset, _, cx| {
            drag.preview(editor.clone(), vec![face.clone()], offset, cx)
        })
        .operation_hints([
            Hint::gesture(
                t!("hints.drag").to_string(),
                t!("hints.duplicate_move").to_string(),
                gpui::Modifiers::control(),
            ),
            Hint::gesture(
                t!("hints.drag").to_string(),
                t!("hints.no_snap").to_string(),
                gpui::Modifiers::alt(),
            ),
        ])
}

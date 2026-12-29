//! Item transfers between timeline and floating pockets.
use std::cell::OnceCell;

use ::ui::{ActiveTheme as _, StyledExt as _};
use gpui::{
    App, Context, Empty, Entity, EntityId, Pixels, Point, Render, Window, div, point, prelude::*,
    px,
};
use rust_i18n::t;
use zerium_core::project::{ItemId, PocketId, PocketTarget, TimelineEditor};

use super::{ItemFace, MAX_ROWS, WIDTH, Workspace, pocket_frame, pocket_height, pocket_list};
use crate::ui::panels::timeline::Timeline;

const HINT_HEIGHT: f32 = 22.;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ItemOrigin {
    Timeline(EntityId),
    Pocket { pocket: PocketId, item: ItemId },
}

pub(crate) struct ItemDrag {
    pub(crate) origin: ItemOrigin,
    // GPUI creates the drag view only once the pointer crosses the drag threshold.
    preview: OnceCell<Entity<ItemPreview>>,
}

impl ItemDrag {
    pub(crate) fn new(origin: ItemOrigin) -> Self {
        Self {
            origin,
            preview: OnceCell::new(),
        }
    }

    pub(crate) fn preview(
        &self,
        editor: Entity<TimelineEditor>,
        faces: Vec<ItemFace>,
        offset: Point<Pixels>,
        cx: &mut App,
    ) -> Entity<ItemPreview> {
        cx.stop_propagation();
        self.preview
            .get_or_init(|| {
                cx.new(|_| ItemPreview {
                    origin: self.origin,
                    editor,
                    faces,
                    offset,
                    target: None,
                })
            })
            .clone()
    }

    pub(crate) fn from_timeline(cx: &Context<Timeline>) -> bool {
        cx.active_drag_value::<Self>()
            .is_some_and(|drag| drag.origin == ItemOrigin::Timeline(cx.entity_id()))
    }

    fn active_preview(cx: &App) -> Option<&Entity<ItemPreview>> {
        cx.active_drag_value::<Self>()?.preview.get()
    }

    pub(crate) fn over_pocket(cx: &App) -> bool {
        Self::active_preview(cx).is_some_and(|view| view.read(cx).target.is_some())
    }
}

impl Workspace {
    pub(in crate::ui::workspace) fn pocket_drop_area(
        &self,
        id: &'static str,
        cx: &Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        Self::pocket_target(div().id(id).size_full(), PocketTarget::New, cx)
    }

    pub(super) fn pocket_target(
        element: gpui::Stateful<gpui::Div>,
        target: PocketTarget,
        cx: &Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let colors = cx.theme().colors;
        element
            .on_drag_hover::<ItemDrag>(cx.listener(move |this, hovered: &bool, _, cx| {
                let Some(view) = ItemDrag::active_preview(cx).cloned() else {
                    return;
                };
                if !hovered && view.read(cx).target != Some(target) {
                    return;
                }
                let from_timeline = matches!(view.read(cx).origin, ItemOrigin::Timeline(_));
                view.update(cx, |preview, cx| {
                    preview.target = hovered.then_some(target);
                    cx.notify();
                });
                if from_timeline {
                    this.timeline.update(cx, |_, cx| cx.notify());
                }
            }))
            .drag_over::<ItemDrag>(move |style, drag, window, cx| {
                if matches!(target, PocketTarget::Existing(_))
                    && drag
                        .preview
                        .get()
                        .is_some_and(|view| view.read(cx).destination(window, cx) == Some(target))
                {
                    style.border_color(colors.primary)
                } else {
                    style
                }
            })
            .on_drop(cx.listener(move |this, drag: &ItemDrag, window, cx| {
                let result = match drag.origin {
                    ItemOrigin::Timeline(pane) if pane == this.timeline.entity_id() => this
                        .timeline
                        .update(cx, |timeline, cx| timeline.drop_in_pocket(target, cx)),
                    ItemOrigin::Timeline(_) => None,
                    ItemOrigin::Pocket { pocket, item } => this.editor.update(cx, |editor, cx| {
                        let id = editor.transfer_pocket_item(
                            pocket,
                            item,
                            target,
                            window.modifiers().control,
                        )?;
                        cx.notify();
                        Some(id)
                    }),
                };
                if let Some(id) = result {
                    if target == PocketTarget::New {
                        this.pocket_windows.raise(
                            id,
                            window.mouse_position()
                                - point(px(WIDTH / 2.), px(pocket_height(1) / 2.)),
                        );
                    }
                    cx.notify();
                }
            }))
    }
}

pub(crate) struct ItemPreview {
    origin: ItemOrigin,
    editor: Entity<TimelineEditor>,
    faces: Vec<ItemFace>,
    offset: Point<Pixels>,
    target: Option<PocketTarget>,
}

impl ItemPreview {
    fn destination(&self, window: &Window, cx: &App) -> Option<PocketTarget> {
        self.target.filter(|&target| match self.origin {
            ItemOrigin::Timeline(_) => true,
            ItemOrigin::Pocket { pocket, item } => self.editor.read(cx).can_transfer_pocket_item(
                pocket,
                item,
                target,
                window.modifiers().control,
            ),
        })
    }
}

impl Render for ItemPreview {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let target = self.destination(window, cx);
        if matches!(self.origin, ItemOrigin::Timeline(_)) && target.is_none() {
            return Empty.into_any_element();
        }
        let colors = cx.theme().colors;
        let count = self.faces.len();
        let height = pocket_height(count) + if target.is_some() { HINT_HEIGHT } else { 0. };
        let cursor = window.mouse_position();
        let size = window.viewport_size();
        let shift = |pos: Pixels, limit: Pixels, length: f32| {
            if pos + px(length + 12.) > limit {
                -px(length + 12.)
            } else {
                px(12.)
            }
        };
        // GPUI positions the root at the original grab point, which may be
        // several screens away for long clips. Position its child by the cursor.
        div()
            .relative()
            .size_0()
            .child(
                pocket_frame(colors)
                    .absolute()
                    .left(self.offset.x + shift(cursor.x, size.width, WIDTH))
                    .top(self.offset.y + shift(cursor.y, size.height, height))
                    .w(px(WIDTH))
                    .h(px(height))
                    .border_color(colors.primary)
                    .when_some(target, |this, target| {
                        let mut label = match target {
                            PocketTarget::New => t!("pocket.create").to_string(),
                            PocketTarget::Existing(_) => t!("pocket.append").to_string(),
                        };
                        if count > 1 {
                            label.push_str(&format!(" ({count})"));
                        }
                        this.child(
                            div()
                                .h(px(HINT_HEIGHT))
                                .flex()
                                .items_center()
                                .px_1()
                                .font_semibold()
                                .child(label),
                        )
                    })
                    .child(
                        pocket_list().children(
                            self.faces
                                .iter()
                                .take(MAX_ROWS)
                                .map(|face| face.render(colors)),
                        ),
                    ),
            )
            .into_any_element()
    }
}

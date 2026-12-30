//! Animation rows are inserted into an otherwise implicit sequence of layer rows.
use std::{collections::HashSet, rc::Rc};

use gpui::{Context, point, px};
use zerium_core::project::{LayerId, ScalarAddress, TimelineEditor};

use crate::ui::panels::{
    animation::animation_property_label,
    timeline::{LAYER_HEIGHT, Timeline, interaction::DragEdit, layer_scroll_base},
};
use crate::ui::workspace::ItemDrag;

#[derive(Clone, Default)]
pub(crate) struct TimelineRows {
    animations: Vec<AnimationRow>,
    revision: Option<u64>,
}

#[derive(Clone)]
pub(crate) struct AnimationRow {
    pub(crate) index: usize,
    pub(crate) layer: LayerId,
    pub(crate) address: ScalarAddress,
    pub(crate) label: String,
}

pub(crate) enum TimelineRow<'a> {
    Layer(LayerId),
    Property(&'a AnimationRow),
}

impl TimelineRow<'_> {
    pub(crate) fn layer(&self) -> LayerId {
        match self {
            Self::Layer(layer) => *layer,
            Self::Property(row) => row.layer,
        }
    }
}

impl TimelineRows {
    fn new(editor: &TimelineEditor, expanded: &HashSet<LayerId>) -> Self {
        let mut items = editor
            .selected_items()
            .filter(|(layer, _)| expanded.contains(layer))
            .collect::<Vec<_>>();
        items.sort_by_key(|(layer, item)| (layer.get(), item.start(), item.id().get()));
        let mut animations = Vec::new();
        for (layer, item) in items {
            let mut tracks = item.animated_properties();
            tracks.sort_unstable();
            for address in tracks {
                let Some(mut label) = animation_property_label(editor, &address) else {
                    continue;
                };
                if let Some(effect) = address.effect_id().and_then(|id| item.effect(id)) {
                    label = format!("{} › {label}", effect.schema().label());
                }
                animations.push(AnimationRow {
                    index: layer.get() as usize + animations.len() + 1,
                    layer,
                    address,
                    label,
                });
            }
        }
        Self {
            animations,
            revision: Some(editor.project_revision()),
        }
    }

    pub(crate) fn animations(&self) -> &[AnimationRow] {
        &self.animations
    }

    pub(crate) fn layer_row(&self, layer: LayerId) -> usize {
        layer.get() as usize
            + self
                .animations
                .partition_point(|row| row.layer.get() < layer.get())
    }

    pub(crate) fn row(&self, index: usize) -> TimelineRow<'_> {
        let before = self.animations.partition_point(|row| row.index < index);
        if let Some(row) = self.animations.get(before).filter(|row| row.index == index) {
            TimelineRow::Property(row)
        } else {
            TimelineRow::Layer(LayerId::new((index - before) as u64))
        }
    }

    fn anchored_offset(
        &self,
        next: &Self,
        offset: f32,
        height: f32,
        drag_layer: Option<LayerId>,
    ) -> f32 {
        let index = drag_layer.map_or_else(
            || (-offset / height).floor().max(0.) as usize,
            |layer| self.layer_row(layer),
        );
        let viewport_y = offset + index as f32 * height;
        let (next_index, viewport_y) = match self.row(index) {
            TimelineRow::Layer(layer) => (next.layer_row(layer), viewport_y),
            TimelineRow::Property(row) => {
                if let Some(next_row) = next.animations.iter().find(|r| r.address == row.address) {
                    (next_row.index, viewport_y)
                } else {
                    // A hidden property returns to its parent layer header.
                    (next.layer_row(row.layer), 0.)
                }
            }
        };
        (viewport_y - next_index as f32 * height).min(0.)
    }
}

impl Timeline {
    pub(crate) fn rebuild_rows(&mut self, cx: &Context<Self>) {
        let anchor = match &self.drag {
            Some(DragEdit::Move { layer, .. }) if ItemDrag::from_timeline(cx) => Some(*layer),
            // Presses and box selection keep the original hit geometry until release.
            Some(DragEdit::Move { .. } | DragEdit::Resize(_)) => return,
            _ if self.selection_drag.is_some() => return,
            _ => None,
        };
        let editor = self.editor.read(cx);
        if let Some(selection) = &mut self.stop_selection {
            selection.validate(editor);
        }
        let rows = if anchor.is_some() {
            TimelineRows::default()
        } else {
            let selection = editor
                .selected_items()
                .map(|(layer, item)| (item.id(), layer))
                .collect::<HashSet<_>>();
            if selection != self.last_item_selection {
                self.expanded_layers
                    .extend(selection.iter().map(|(_, layer)| *layer));
                self.last_item_selection = selection;
            } else if self.rows.revision == Some(editor.project_revision()) {
                // Scrolling and playhead changes leave the row layout intact.
                return;
            }
            TimelineRows::new(editor, &self.expanded_layers)
        };
        let scroll = layer_scroll_base(&self.layer_scroll);
        let offset = scroll.offset();
        scroll.set_offset(point(
            offset.x,
            px(self
                .rows
                .anchored_offset(&rows, f32::from(offset.y), LAYER_HEIGHT, anchor)),
        ));
        self.rows = Rc::new(rows);
    }

    pub(crate) fn toggle_animation_rows(&mut self, layer: LayerId, cx: &mut Context<Self>) {
        Rc::make_mut(&mut self.rows).revision = None;
        if !self.expanded_layers.remove(&layer) {
            self.expanded_layers.insert(layer);
        }
        let editor = self.editor.read(cx);
        if let Some(selection) = &mut self.stop_selection {
            selection.keys.retain(|(address, _)| {
                editor
                    .item_layer(address.item_id())
                    .is_some_and(|layer| self.expanded_layers.contains(&layer))
            });
        }
        cx.notify();
    }
}

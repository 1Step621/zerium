//! Item storage and the per-layer placement index that keeps items ordered.

use std::{collections::HashSet, sync::Arc};

use super::TimelineDocument;
use crate::{
    project::{ItemId, LayerId, TimelineItem},
    time::{Frame, Time},
};

/// One stored item with the layer that owns it.
#[derive(Clone)]
pub(super) struct StoredItem {
    layer: LayerId,
    item: Arc<TimelineItem>,
}

impl TimelineDocument {
    pub(crate) fn item(&self, id: ItemId) -> Option<&TimelineItem> {
        self.items.get(&id).map(|stored| stored.item.as_ref())
    }

    pub(crate) fn item_layer(&self, id: ItemId) -> Option<LayerId> {
        self.items.get(&id).map(|stored| stored.layer)
    }

    pub(crate) fn is_item_visible(&self, id: ItemId) -> bool {
        self.items.get(&id).is_some_and(|stored| {
            !stored.item.is_hidden() && !self.hidden_layers.contains(&stored.layer)
        })
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub(crate) fn last_occupied_layer(&self) -> Option<LayerId> {
        self.layers.keys().next_back().copied()
    }

    pub(crate) fn end_frame_exclusive(&self) -> Frame {
        self.layers
            .values()
            .filter_map(|ids| ids.last())
            .map(|id| self.items[id].item.end_exclusive())
            .max()
            .unwrap_or(Frame::ZERO)
    }

    fn ids_on_layer(&self, layer: LayerId) -> &[ItemId] {
        self.layers.get(&layer).map_or(&[], Vec::as_slice)
    }

    pub(crate) fn items_on_layer(
        &self,
        layer: LayerId,
    ) -> impl DoubleEndedIterator<Item = &TimelineItem> {
        self.ids_on_layer(layer)
            .iter()
            .map(|id| self.items[id].item.as_ref())
    }

    pub(crate) fn items_in_time_range(
        &self,
        layer: LayerId,
        start: Time,
        end: Time,
    ) -> impl Iterator<Item = &TimelineItem> {
        // Non-overlapping items are ordered by both start and end. Compare in
        // time units so a partial frame at either viewport edge stays visible.
        let ids = self.ids_on_layer(layer);
        let at = |frame| Time::from_frame(frame, self.frame_rate);
        let first = ids.partition_point(|id| at(self.items[id].item.end_exclusive()) <= start);
        ids[first..]
            .iter()
            .map(|id| self.items[id].item.as_ref())
            .take_while(move |item| start < end && at(item.start()) < end)
    }

    pub(crate) fn item_at(&self, layer: LayerId, frame: Frame) -> Option<&TimelineItem> {
        let ids = self.ids_on_layer(layer);
        let index = ids.partition_point(|id| self.items[id].item.end_exclusive() <= frame);
        let item = self.items[ids.get(index)?].item.as_ref();
        (item.start() <= frame).then_some(item)
    }

    pub(crate) fn overlaps_on_layer_excluding(
        &self,
        layer: LayerId,
        start: Frame,
        end: Frame,
        excluded: &HashSet<ItemId>,
    ) -> bool {
        let ids = self.ids_on_layer(layer);
        let first = ids.partition_point(|id| self.items[id].item.end_exclusive() <= start);
        ids[first..]
            .iter()
            .take_while(|id| self.items[id].item.start() < end)
            .any(|id| !excluded.contains(id))
    }

    /// A layer can contribute at most one active item at a given time.
    pub(crate) fn active_source_item_ids_at_time(&self, time: Time) -> Vec<ItemId> {
        let at = |frame| Time::from_frame(frame, self.frame_rate);
        let mut active = Vec::new();
        for ids in self.layers.values() {
            let index = ids.partition_point(|id| at(self.items[id].item.end_exclusive()) <= time);
            if let Some(id) = ids.get(index)
                && at(self.items[id].item.start()) <= time
            {
                active.push(*id);
            }
        }
        active
    }

    pub(crate) fn items(&self) -> Vec<&TimelineItem> {
        self.layers
            .values()
            .flatten()
            .map(|id| self.items[id].item.as_ref())
            .collect()
    }

    /// All consumers share the same layer and placement order.
    pub(crate) fn items_with_layers(&self) -> Vec<(LayerId, &TimelineItem)> {
        let mut items = Vec::with_capacity(self.items.len());
        for (&layer, ids) in &self.layers {
            for id in ids {
                items.push((layer, self.items[id].item.as_ref()));
            }
        }
        items
    }

    pub(crate) fn source_items(&self) -> Vec<(LayerId, TimelineItem)> {
        self.items_with_layers()
            .into_iter()
            .map(|(layer, item)| (layer, item.clone()))
            .collect()
    }

    /// Publish one item and update the layer index through the same path for
    /// insertion and replacement.
    pub(super) fn insert(&mut self, layer: LayerId, item: TimelineItem) {
        let id = item.id();
        if let Some(stored) = self.items.get_mut(&id)
            && stored.layer == layer
            && stored.item.start() == item.start()
        {
            stored.item = Arc::new(item);
            return;
        }
        self.remove(id);
        let ids = self.layers.entry(layer).or_default();
        let index = ids.partition_point(|existing| {
            (self.items[existing].item.start(), *existing) < (item.start(), id)
        });
        ids.insert(index, id);
        self.items.insert(
            id,
            StoredItem {
                layer,
                item: Arc::new(item),
            },
        );
    }

    pub(super) fn remove(&mut self, id: ItemId) {
        let Some(StoredItem { layer, .. }) = self.items.remove(&id) else {
            return;
        };
        if let Some(ids) = self.layers.get_mut(&layer) {
            ids.retain(|candidate| *candidate != id);
            if ids.is_empty() {
                self.layers.remove(&layer);
            }
        }
    }

    #[cfg(debug_assertions)]
    pub(super) fn assert_consistent(&self) {
        debug_assert_eq!(
            self.items.len(),
            self.layers.values().map(Vec::len).sum::<usize>()
        );
        for (layer, ids) in &self.layers {
            for id in ids {
                let stored = &self.items[id];
                debug_assert_eq!(stored.layer, *layer);
                debug_assert_eq!(stored.item.id(), *id);
            }

            for pair in ids.windows(2) {
                debug_assert!(
                    self.items[&pair[0]].item.end_exclusive() <= self.items[&pair[1]].item.start()
                );
            }
        }
    }
}

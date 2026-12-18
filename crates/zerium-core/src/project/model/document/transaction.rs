//! Item changes validated as a batch before publication.

use std::collections::HashSet;

use crate::project::{ItemId, LayerId, TimelineDocument, TimelineEditError, TimelineItem};

/// One requested change to the items of a document.
pub(crate) enum ItemChange {
    /// Place a new item in free space.
    Insert { item: TimelineItem, layer: LayerId },
    /// Insert a complete item at its exact position.
    InsertAt { item: TimelineItem, layer: LayerId },
    /// Replace an existing item, optionally moving it to another layer.
    Replace {
        item: TimelineItem,
        layer: Option<LayerId>,
    },
    /// Remove an existing item.
    Remove(ItemId),
}

/// Fully validated changes. Publication has no remaining failure path.
pub(crate) struct PreparedItemEdits {
    upserts: Vec<(LayerId, TimelineItem)>,
    removals: HashSet<ItemId>,
}

impl PreparedItemEdits {
    pub(crate) fn is_empty(&self) -> bool {
        self.upserts.is_empty() && self.removals.is_empty()
    }
}

impl TimelineDocument {
    /// Validate insertions, replacements, and removals of one batch.
    pub(crate) fn prepare_item_changes(
        &self,
        changes: impl IntoIterator<Item = ItemChange>,
    ) -> Result<PreparedItemEdits, TimelineEditError> {
        let changes = changes.into_iter().collect::<Vec<_>>();
        let mut removals = HashSet::new();
        for change in &changes {
            if let ItemChange::Remove(id) = change {
                if self.item(*id).is_none() {
                    return Err(TimelineEditError::ItemNotFound(*id));
                }
                removals.insert(*id);
            }
        }
        let mut upserts: Vec<(LayerId, TimelineItem)> = Vec::new();
        for change in changes {
            match change {
                ItemChange::Remove(_) => {}
                ItemChange::Insert { mut item, layer } => {
                    item.validate_playback(self.frame_rate)?;
                    let start = self
                        .free_start_at_or_after(
                            layer,
                            item.start(),
                            item.duration(),
                            &removals,
                            &upserts,
                        )
                        .ok_or(TimelineEditError::PlacementUnavailable)?;
                    item.move_to(start);
                    upserts.push((layer, item));
                }
                ItemChange::InsertAt { item, layer } => {
                    item.validate_playback(self.frame_rate)?;
                    upserts.push((layer, item));
                }
                ItemChange::Replace { item, layer } => {
                    let id = item.id();
                    let previous_layer = self
                        .item_layer(id)
                        .ok_or(TimelineEditError::ItemNotFound(id))?;
                    let layer = layer.unwrap_or(previous_layer);
                    item.validate_playback(self.frame_rate)?;
                    if previous_layer != layer || self.item(id) != Some(&item) {
                        upserts.push((layer, item));
                    }
                }
            }
        }

        let ids = upserts
            .iter()
            .map(|(_, item)| item.id())
            .chain(removals.iter().copied())
            .collect::<HashSet<_>>();
        if ids.len() != upserts.len() + removals.len() {
            return Err(TimelineEditError::PlacementUnavailable);
        }
        if Self::overlapping_layer(&upserts).is_some() {
            return Err(TimelineEditError::PlacementUnavailable);
        }
        for (layer, item) in &upserts {
            let placement_changed = match self.item(item.id()) {
                Some(original) => {
                    original.start() != item.start()
                        || original.duration() != item.duration()
                        || self.item_layer(item.id()) != Some(*layer)
                }
                None => true,
            };
            if placement_changed
                && self.overlaps_on_layer_excluding(
                    *layer,
                    item.start(),
                    item.end_exclusive(),
                    &ids,
                )
            {
                return Err(TimelineEditError::PlacementUnavailable);
            }
        }
        Ok(PreparedItemEdits { upserts, removals })
    }

    pub(crate) fn publish_item_edits(&mut self, edits: PreparedItemEdits) {
        for id in edits.removals {
            self.remove(id);
        }
        for (layer, item) in edits.upserts {
            self.insert(layer, item);
        }
        #[cfg(debug_assertions)]
        self.assert_consistent();
    }
}

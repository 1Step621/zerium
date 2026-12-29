//! Item storage, layer indexes, and validation and publication of detached item edits.

mod placement;
mod store;
mod transaction;

use std::collections::{BTreeMap, HashMap, HashSet};

pub use self::placement::{ResizeEdge, ResizeMode};
use self::store::StoredItem;
pub(crate) use self::{
    placement::{ItemBounds, translate_items},
    transaction::ItemChange,
};
use crate::{
    project::model::{ItemId, LayerId, ProjectSettingsError, item::TimelineItem},
    time::FrameRate,
};

#[derive(Clone)]
pub(crate) struct TimelineDocument {
    frame_rate: FrameRate,
    items: HashMap<ItemId, StoredItem>,
    // Ordered first by layer, then by start frame. Only store.rs updates the index.
    layers: BTreeMap<LayerId, Vec<ItemId>>,
    hidden_layers: HashSet<LayerId>,
}

impl TimelineDocument {
    pub(crate) fn new(frame_rate: FrameRate) -> Self {
        Self {
            frame_rate,
            items: HashMap::new(),
            layers: BTreeMap::new(),
            hidden_layers: HashSet::new(),
        }
    }

    pub(crate) fn from_items(
        frame_rate: FrameRate,
        items: Vec<(LayerId, TimelineItem)>,
        hidden_layers: impl IntoIterator<Item = LayerId>,
    ) -> Self {
        let mut document = Self::new(frame_rate);
        document.hidden_layers.extend(hidden_layers);
        for (layer, item) in items {
            document.insert(layer, item);
        }
        #[cfg(debug_assertions)]
        document.assert_consistent();
        document
    }

    pub(crate) fn frame_rate(&self) -> FrameRate {
        self.frame_rate
    }

    pub(crate) fn hidden_layer_ids(&self) -> &HashSet<LayerId> {
        &self.hidden_layers
    }

    pub(crate) fn toggle_layer_visibility(&mut self, layer: LayerId) {
        if !self.hidden_layers.remove(&layer) {
            self.hidden_layers.insert(layer);
        }
    }

    pub(crate) fn retimed(&self, frame_rate: FrameRate) -> Result<Self, ProjectSettingsError> {
        if self.frame_rate == frame_rate {
            return Ok(self.clone());
        }
        let items = Self::retime_items(self.items_with_layers(), self.frame_rate, frame_rate)?;
        Ok(Self::from_items(
            frame_rate,
            items,
            self.hidden_layer_ids().iter().copied(),
        ))
    }

    /// Retiming a detached group must enforce the same overlap rules as a scene.
    pub(crate) fn retime_items<'a>(
        items: impl IntoIterator<Item = (LayerId, &'a TimelineItem)>,
        from: FrameRate,
        to: FrameRate,
    ) -> Result<Vec<(LayerId, TimelineItem)>, ProjectSettingsError> {
        let items = items
            .into_iter()
            .map(|(layer, item)| Ok((layer, item.retimed(from, to)?)))
            .collect::<Result<Vec<_>, ProjectSettingsError>>()?;
        if Self::overlapping_layer(&items).is_some() {
            return Err(ProjectSettingsError::ItemsOverlap);
        }
        Ok(items)
    }

    /// Validate complete batches before loading or changing project cadence.
    pub(crate) fn overlapping_layer(items: &[(LayerId, TimelineItem)]) -> Option<LayerId> {
        let mut ranges = items
            .iter()
            .map(|(layer, item)| (*layer, item.start(), item.end_exclusive()))
            .collect::<Vec<_>>();
        ranges.sort_unstable();
        ranges.windows(2).find_map(|pair| {
            let (layer, _, end) = pair[0];
            (layer == pair[1].0 && end > pair[1].1).then_some(layer)
        })
    }
}

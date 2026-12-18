//! Addresses of whole properties and individual components.

use std::sync::Arc;

use crate::{
    project::{EffectInstanceId, ItemId},
    property::PropertyCoord,
};

/// One complete property on an item or one of its effects, including empty arrays.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PropertyAddress {
    item_id: ItemId,
    effect_id: Option<EffectInstanceId>,
    property_id: Arc<str>,
}

impl PropertyAddress {
    pub fn new(
        item_id: ItemId,
        effect_id: Option<EffectInstanceId>,
        property_id: impl Into<Arc<str>>,
    ) -> Self {
        Self {
            item_id,
            effect_id,
            property_id: property_id.into(),
        }
    }

    pub fn item_id(&self) -> ItemId {
        self.item_id
    }

    pub fn effect_id(&self) -> Option<EffectInstanceId> {
        self.effect_id
    }

    pub fn property_id(&self) -> &str {
        &self.property_id
    }

    pub fn at(&self, coord: PropertyCoord) -> ScalarAddress {
        ScalarAddress {
            property: self.clone(),
            coord,
        }
    }
}

/// One editable component. The coordinate is relative to its owning property.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ScalarAddress {
    property: PropertyAddress,
    coord: PropertyCoord,
}

impl ScalarAddress {
    pub fn new(
        item_id: ItemId,
        effect_id: Option<EffectInstanceId>,
        property_id: impl Into<Arc<str>>,
        coord: PropertyCoord,
    ) -> Self {
        Self {
            property: PropertyAddress::new(item_id, effect_id, property_id),
            coord,
        }
    }

    pub fn single(
        item_id: ItemId,
        effect_id: Option<EffectInstanceId>,
        property_id: impl Into<Arc<str>>,
    ) -> Self {
        Self::new(item_id, effect_id, property_id, PropertyCoord::SINGLE)
    }

    pub fn property(&self) -> &PropertyAddress {
        &self.property
    }

    pub fn coord(&self) -> PropertyCoord {
        self.coord
    }

    pub fn item_id(&self) -> ItemId {
        self.property.item_id
    }

    pub fn effect_id(&self) -> Option<EffectInstanceId> {
        self.property.effect_id
    }
}

#[derive(Clone, Copy, Debug)]
pub enum ArrayEdit {
    Push,
    Remove(usize),
    Move { from: usize, to: usize },
}

impl ArrayEdit {
    pub fn remap_index(&self, index: usize) -> Option<usize> {
        match *self {
            Self::Push => Some(index),
            Self::Remove(deleted) => match index.cmp(&deleted) {
                std::cmp::Ordering::Less => Some(index),
                std::cmp::Ordering::Equal => None,
                std::cmp::Ordering::Greater => Some(index - 1),
            },
            Self::Move { from, to } => Some(if index == from {
                to
            } else if from < index && index <= to {
                index - 1
            } else if to <= index && index < from {
                index + 1
            } else {
                index
            }),
        }
    }
}

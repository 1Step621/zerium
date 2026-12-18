//! Evaluated values of the properties requested from an item or effect.
use std::{collections::BTreeMap, sync::Arc};

use crate::{
    project::model::properties::Property,
    property::{PropertyCoord, ScalarValue},
};

#[derive(Clone, Debug, PartialEq)]
pub struct SampledProperties(Arc<BTreeMap<Arc<str>, Property<ScalarValue>>>);

impl SampledProperties {
    pub(super) fn new(properties: BTreeMap<Arc<str>, Property<ScalarValue>>) -> Self {
        Self(Arc::new(properties))
    }

    pub fn array_len(&self, id: &str) -> Option<usize> {
        self.0.get(id)?.array_len()
    }

    pub fn get(&self, id: &str) -> Option<&ScalarValue> {
        self.0.get(id)?.single_component()
    }

    pub fn get_at(&self, id: &str, coord: PropertyCoord) -> Option<&ScalarValue> {
        self.0.get(id)?.get(coord)
    }

    pub(crate) fn elements(&self, id: &str) -> Option<&[Vec<ScalarValue>]> {
        Some(self.0.get(id)?.elements())
    }

    /// Read one scalar per array element. Tuple arrays require explicit coordinates.
    pub fn scalar_array(&self, id: &str) -> Option<Vec<&ScalarValue>> {
        let Property::Array(elements) = self.0.get(id)? else {
            return None;
        };
        elements
            .iter()
            .map(|element| match element.as_slice() {
                [value] => Some(value),
                _ => None,
            })
            .collect()
    }

    pub fn to_elements(&self) -> BTreeMap<String, Vec<Vec<ScalarValue>>> {
        self.0
            .iter()
            .map(|(id, property)| (id.to_string(), property.elements().to_vec()))
            .collect()
    }
}

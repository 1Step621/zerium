//! Coordinates shared by property schemas and project property keys.

/// A scalar row within a property. Both indices start at zero; a non-array
/// property has a single element at index zero.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct PropertyCoord {
    pub element_index: usize,
    pub component_index: usize,
}

impl PropertyCoord {
    /// First element and first component; the only row of a standalone scalar.
    pub const SINGLE: Self = Self {
        element_index: 0,
        component_index: 0,
    };

    pub const fn new(element_index: usize, component_index: usize) -> Self {
        Self {
            element_index,
            component_index,
        }
    }
}

//! Property schemas and scalar resolution.
mod constraints;
mod metadata;
mod persistence;
mod scalar;
mod types;

use serde::Serialize;
use std::ops::RangeInclusive;

pub use constraints::PropertyConstraints;
pub use metadata::{PropertyUi, TextEditor};
pub use scalar::ScalarSchema;
pub use types::{EnumPropertyType, EnumVariant, ScalarPropertyType};

use crate::{
    localized_text::LocalizedText,
    property::{PropertyCoord, PropertyError, ScalarValue, SchemaError},
};

const MAX_TUPLE_ELEMENTS: usize = 64;
const MAX_ARRAY_ITEMS: usize = 1_000_000;

/// Each element is one scalar or a fixed-width tuple. Only properties can repeat.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
enum ElementSchema {
    Tuple { tuple: Box<[ScalarSchema]> },
    Scalar(Box<ScalarSchema>),
}

impl ElementSchema {
    fn components(&self) -> &[ScalarSchema] {
        match self {
            Self::Tuple { tuple } => tuple,
            Self::Scalar(scalar) => std::slice::from_ref(scalar),
        }
    }
}

/// The shape beyond a single element: permitted length and initial elements.
#[derive(Clone, Debug, PartialEq)]
struct ArrayDefinition {
    length: RangeInclusive<usize>,
    initial: Vec<Vec<ScalarValue>>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PropertySchema {
    id: String,
    label: LocalizedText,
    #[serde(flatten)]
    element: ElementSchema,
    #[serde(skip_serializing_if = "Option::is_none")]
    array: Option<ArrayDefinition>,
}

impl PropertySchema {
    pub(crate) fn new_scalar(id: String, label: LocalizedText, scalar: ScalarSchema) -> Self {
        Self {
            id,
            label,
            element: ElementSchema::Scalar(Box::new(scalar)),
            array: None,
        }
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub(crate) fn rename(&mut self, label: String) {
        self.label = label.into();
    }

    pub fn label(&self) -> &str {
        self.label.resolve()
    }

    pub fn array_bounds(&self) -> Option<&RangeInclusive<usize>> {
        self.array.as_ref().map(|array| &array.length)
    }

    pub(crate) fn initial_array(&self) -> Option<&[Vec<ScalarValue>]> {
        self.array.as_ref().map(|array| array.initial.as_slice())
    }

    pub fn components(&self) -> &[ScalarSchema] {
        self.element.components()
    }

    pub fn is_tuple(&self) -> bool {
        matches!(self.element, ElementSchema::Tuple { .. })
    }

    /// The scalar element type, including arrays of scalars.
    pub fn scalar_element(&self) -> Option<&ScalarSchema> {
        match &self.element {
            ElementSchema::Scalar(scalar) => Some(scalar),
            ElementSchema::Tuple { .. } => None,
        }
    }

    pub fn scalar(&self, coord: PropertyCoord) -> Option<&ScalarSchema> {
        if coord.element_index != 0 && self.array.is_none() {
            return None;
        }
        self.components().get(coord.component_index)
    }

    /// Only standalone scalars can be used as scene arguments.
    pub fn single_scalar(&self) -> Option<&ScalarSchema> {
        if self.array.is_some() {
            return None;
        }
        self.scalar_element()
    }

    fn single_scalar_mut(&mut self) -> Option<&mut ScalarSchema> {
        match &mut self.element {
            ElementSchema::Scalar(scalar) if self.array.is_none() => Some(scalar),
            _ => None,
        }
    }

    /// Consume the declaration and separate the bindable input from its evaluation limits.
    pub(crate) fn into_argument_parts(self) -> Option<(Self, PropertyConstraints)> {
        let Self {
            id,
            label,
            element: ElementSchema::Scalar(scalar),
            array: None,
        } = self
        else {
            return None;
        };
        let (input, limits) = scalar.into_argument_input();
        Some((Self::new_scalar(id, label, input), limits))
    }

    pub(crate) fn set_scalar_default(&mut self, value: ScalarValue) -> Result<bool, PropertyError> {
        let Some(scalar) = self.single_scalar_mut() else {
            return Err(self.invalid_value());
        };
        scalar
            .set_default(value)
            .map_err(|source| PropertyError::InvalidSchema {
                property_id: self.id.clone(),
                source,
            })
    }

    pub(crate) fn map_default_file(
        &mut self,
        map: impl FnOnce(&std::path::Path) -> std::path::PathBuf,
    ) -> Option<()> {
        self.single_scalar_mut()?.map_default_file(map);
        Some(())
    }

    /// Check complete elements, in component order.
    pub(crate) fn validate_elements<T>(
        &self,
        elements: &[Vec<T>],
        accepts: impl Fn(&ScalarSchema, &T) -> bool,
    ) -> Result<(), PropertyError> {
        self.validate_count(elements.len())?;
        let components = self.components();
        if elements.iter().any(|element| {
            element.len() != components.len()
                || element
                    .iter()
                    .zip(components)
                    .any(|(value, component)| !accepts(component, value))
        }) {
            return Err(self.invalid_value());
        }
        Ok(())
    }

    /// Check the number of elements in a complete property.
    pub(crate) fn validate_count(&self, count: usize) -> Result<(), PropertyError> {
        if self
            .array_bounds()
            .map_or(count == 1, |bounds| bounds.contains(&count))
        {
            Ok(())
        } else if count == 0 {
            Err(PropertyError::MissingProperty {
                property_id: self.id.clone(),
            })
        } else {
            Err(self.invalid_value())
        }
    }

    pub(crate) fn invalid_value(&self) -> PropertyError {
        PropertyError::InvalidValue {
            property_id: self.id.clone(),
        }
    }

    pub(crate) fn validate(&self) -> Result<(), PropertyError> {
        let invalid = |source| PropertyError::InvalidSchema {
            property_id: self.id.clone(),
            source,
        };
        if self.id.trim().is_empty() {
            return Err(invalid(SchemaError::EmptyId));
        }
        if self.label.is_empty() {
            return Err(invalid(SchemaError::EmptyLabel));
        }
        if let Some(bounds) = self.array_bounds()
            && (bounds.is_empty() || !(1..=MAX_ARRAY_ITEMS).contains(bounds.end()))
        {
            return Err(invalid(SchemaError::ArrayBounds {
                min: *bounds.start(),
                max: *bounds.end(),
            }));
        }
        if self.is_tuple() && !(2..=MAX_TUPLE_ELEMENTS).contains(&self.components().len()) {
            return Err(invalid(SchemaError::TupleLength {
                len: self.components().len(),
            }));
        }
        for scalar in self.components() {
            scalar.validate().map_err(invalid)?;
        }
        if let Some(array) = &self.array {
            self.validate_elements(&array.initial, ScalarSchema::accepts)
                .map_err(|_| invalid(SchemaError::ArrayDefault))?;
        }
        Ok(())
    }
}

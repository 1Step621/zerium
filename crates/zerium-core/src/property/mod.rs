//! Shared property contracts, values, validation, and editor metadata.

mod coord;
mod error;
mod scalar;
mod schema;

pub use coord::PropertyCoord;
pub use error::{PropertyError, SchemaError};
pub use scalar::ScalarValue;
pub use schema::{
    EnumPropertyType, EnumVariant, PropertyConstraints, PropertySchema, PropertyUi,
    ScalarPropertyType, ScalarSchema, TextEditor,
};

pub(crate) const MAX_STRING_BYTES: usize = 4_096;

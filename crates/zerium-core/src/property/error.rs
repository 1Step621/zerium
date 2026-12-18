//! Property value failures and schema-definition failures.
use thiserror::Error;

use crate::property::{PropertyCoord, ScalarPropertyType};

/// A value or schema violates its property contract.
#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum PropertyError {
    #[error("missing property '{property_id}'")]
    MissingProperty { property_id: String },
    #[error("unknown property '{property_id}'")]
    UnknownProperty { property_id: String },
    #[error("property '{property_id}' value violates its schema contract")]
    InvalidValue { property_id: String },
    #[error("property '{property_id}' has no component at {coord:?}")]
    InvalidCoordinate {
        property_id: String,
        coord: PropertyCoord,
    },
    #[error("property '{property_id}' is animated or bound at {coord:?}")]
    NotConstant {
        property_id: String,
        coord: PropertyCoord,
    },
    #[error("array operation is outside the bounds of property '{property_id}'")]
    InvalidArrayEdit { property_id: String },
    #[error("property '{property_id}' schema is invalid: {source}")]
    InvalidSchema {
        property_id: String,
        #[source]
        source: SchemaError,
    },
}

/// An invalid property declaration, independent of its owner's identity.
#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum SchemaError {
    #[error("id must not be empty")]
    EmptyId,
    #[error("label must not be empty")]
    EmptyLabel,
    #[error("scalar default does not match its type {expected:?}")]
    DefaultType { expected: ScalarPropertyType },
    #[error("invalid constraints")]
    InvalidConstraints,
    #[error("default violates its constraints")]
    DefaultConstraints,
    #[error("tuple must contain 2–64 scalars (got {len})")]
    TupleLength { len: usize },
    #[error(
        "array length bounds must satisfy 0 <= min_items <= max_items <= 1000000 and max_items >= 1 (got {min}..={max})"
    )]
    ArrayBounds { min: usize, max: usize },
    #[error("array default violates the type, length, or constraints")]
    ArrayDefault,
    #[error("enum values must not be empty")]
    EmptyEnum,
    #[error("enum value {value} is duplicated")]
    DuplicateEnumValue { value: u32 },
    #[error("enum variant {value} label must not be empty")]
    EmptyEnumLabel { value: u32 },
    #[error("enum variant label '{label}' is duplicated for locale '{locale}'")]
    DuplicateEnumLabel { locale: String, label: String },
    #[error("UI drag_step must be positive")]
    InvalidDragStep,
    #[error("UI step must be positive")]
    InvalidStep,
    #[error("UI scalar label must not be empty")]
    EmptyUiLabel,
    #[error("ui.editor requires a string type")]
    EditorType,
    #[error("ui.directory requires a file type without extensions")]
    DirectoryType,
    #[error("ui.extensions requires a file type and unique lowercase extensions")]
    InvalidExtensions,
}

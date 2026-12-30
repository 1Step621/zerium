//! Authoring declarations with plain defaults, separate from runtime value tags.

use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error as _};
use serde_json::Value;

use super::{ArrayDefinition, ElementSchema};
use crate::{
    localized_text::LocalizedText,
    property::{PropertySchema, ScalarPropertyType, ScalarValue},
};

#[derive(Deserialize)]
struct PropertyDeclaration {
    id: String,
    label: LocalizedText,
    #[serde(default, deserialize_with = "present_array")]
    array: Option<ArrayDeclaration>,
    #[serde(flatten)]
    fields: serde_json::Map<String, Value>,
}

// Omission declares a single value. An explicit array must be a complete object.
fn present_array<'de, D: Deserializer<'de>>(d: D) -> Result<Option<ArrayDeclaration>, D::Error> {
    ArrayDeclaration::deserialize(d).map(Some)
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ArrayDeclaration {
    #[serde(default = "one")]
    min_items: usize,
    max_items: usize,
    default: Vec<Value>,
}

fn one() -> usize {
    1
}

// Only array defaults need the surrounding schema to decode plain JSON values.
fn parse_scalar(ty: &ScalarPropertyType, value: Value) -> Result<ScalarValue, serde_json::Error> {
    match ty {
        ScalarPropertyType::File => serde_json::from_value(value).map(ScalarValue::File),
        ScalarPropertyType::F64 => serde_json::from_value(value).map(ScalarValue::F64),
        ScalarPropertyType::F32 => serde_json::from_value(value).map(ScalarValue::F32),
        ScalarPropertyType::I32 => serde_json::from_value(value).map(ScalarValue::I32),
        ScalarPropertyType::U32 => serde_json::from_value(value).map(ScalarValue::U32),
        ScalarPropertyType::Bool => serde_json::from_value(value).map(ScalarValue::Bool),
        ScalarPropertyType::Color => serde_json::from_value(value).map(ScalarValue::Color),
        ScalarPropertyType::Path => serde_json::from_value(value).map(ScalarValue::Path),
        ScalarPropertyType::String => serde_json::from_value(value).map(ScalarValue::String),
        ScalarPropertyType::Enum(_) => serde_json::from_value(value).map(ScalarValue::Enum),
    }
}

fn parse_element(
    element: &ElementSchema,
    value: Value,
) -> Result<Vec<ScalarValue>, serde_json::Error> {
    match element {
        ElementSchema::Scalar(scalar) => Ok(vec![parse_scalar(&scalar.ty(), value)?]),
        ElementSchema::Tuple { tuple } => {
            let Value::Array(values) = value else {
                return Err(serde_json::Error::custom("expected tuple in array default"));
            };
            if values.len() != tuple.len() {
                return Err(serde_json::Error::custom(format!(
                    "expected {} tuple components",
                    tuple.len()
                )));
            }
            tuple
                .iter()
                .zip(values)
                .map(|(scalar, value)| parse_scalar(&scalar.ty(), value))
                .collect()
        }
    }
}

fn element_value(value: &[ScalarValue]) -> Result<Value, serde_json::Error> {
    match value {
        [scalar] => plain_value(scalar),
        tuple => tuple
            .iter()
            .map(plain_value)
            .collect::<Result<_, _>>()
            .map(Value::Array),
    }
}

fn plain_value(value: &ScalarValue) -> Result<Value, serde_json::Error> {
    match value {
        ScalarValue::File(value) => serde_json::to_value(value),
        ScalarValue::F64(value) => serde_json::to_value(value),
        ScalarValue::F32(value) => serde_json::to_value(value),
        ScalarValue::I32(value) => serde_json::to_value(value),
        ScalarValue::U32(value) | ScalarValue::Enum(value) => serde_json::to_value(value),
        ScalarValue::Bool(value) => serde_json::to_value(value),
        ScalarValue::Color(value) => serde_json::to_value(value),
        ScalarValue::String(value) | ScalarValue::Path(value) => serde_json::to_value(value),
    }
}

impl<'de> Deserialize<'de> for PropertySchema {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let PropertyDeclaration {
            id,
            label,
            array,
            mut fields,
        } = PropertyDeclaration::deserialize(deserializer)?;
        let invalid = |error| D::Error::custom(format!("property '{id}': {error}"));
        let element = if let Some(tuple) = fields.remove("tuple") {
            if let Some(field) = fields.keys().next() {
                return Err(D::Error::custom(format!(
                    "unexpected field '{field}' on tuple '{id}'"
                )));
            }
            ElementSchema::Tuple {
                tuple: serde_json::from_value(tuple).map_err(invalid)?,
            }
        } else {
            ElementSchema::Scalar(serde_json::from_value(Value::Object(fields)).map_err(invalid)?)
        };
        let array = if let Some(array) = array {
            Some(ArrayDefinition {
                length: array.min_items..=array.max_items,
                initial: array
                    .default
                    .into_iter()
                    .map(|value| parse_element(&element, value))
                    .collect::<Result<_, _>>()
                    .map_err(invalid)?,
            })
        } else {
            None
        };
        let schema = Self {
            id,
            label,
            element,
            array,
        };
        schema.validate().map_err(D::Error::custom)?;
        Ok(schema)
    }
}

impl Serialize for ArrayDefinition {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        ArrayDeclaration {
            min_items: *self.length.start(),
            max_items: *self.length.end(),
            default: self
                .initial
                .iter()
                .map(|values| element_value(values))
                .collect::<Result<_, _>>()
                .map_err(serde::ser::Error::custom)?,
        }
        .serialize(serializer)
    }
}

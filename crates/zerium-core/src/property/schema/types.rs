//! Scalar type contracts, compatible values, and typed numeric bounds.

use std::collections::{BTreeMap, BTreeSet, HashSet, btree_map::Entry};

use serde::{Deserialize, Serialize};
use std::sync::Arc;

use crate::{
    localized_text::LocalizedText,
    property::{MAX_STRING_BYTES, ScalarValue, SchemaError, path},
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnumVariant {
    pub value: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<LocalizedText>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Vec<EnumVariant>", into = "Vec<EnumVariant>")]
pub struct EnumPropertyType {
    variants: Arc<BTreeMap<u32, Option<LocalizedText>>>,
}

impl EnumPropertyType {
    pub fn variants(&self) -> &BTreeMap<u32, Option<LocalizedText>> {
        &self.variants
    }
}

impl TryFrom<Vec<EnumVariant>> for EnumPropertyType {
    type Error = SchemaError;

    fn try_from(variants: Vec<EnumVariant>) -> Result<Self, Self::Error> {
        if variants.is_empty() {
            return Err(SchemaError::EmptyEnum);
        }
        let mut entries = BTreeMap::new();
        for EnumVariant { value, label } in variants {
            let Entry::Vacant(entry) = entries.entry(value) else {
                return Err(SchemaError::DuplicateEnumValue { value });
            };
            if label.as_ref().is_some_and(LocalizedText::is_empty) {
                return Err(SchemaError::EmptyEnumLabel { value });
            }
            entry.insert(label);
        }
        let locales = entries
            .values()
            .filter_map(Option::as_ref)
            .flat_map(LocalizedText::locales)
            .map(str::to_lowercase)
            .chain(std::iter::once("en-us".to_owned()))
            .collect::<BTreeSet<_>>();
        for locale in locales {
            let mut labels = HashSet::new();
            for (value, label) in &entries {
                let label = label.as_ref().map_or_else(
                    || value.to_string(),
                    |label| label.resolve_for(&locale).to_lowercase(),
                );
                if !labels.insert(label.clone()) {
                    return Err(SchemaError::DuplicateEnumLabel { locale, label });
                }
            }
        }
        Ok(Self {
            variants: Arc::new(entries),
        })
    }
}

impl From<EnumPropertyType> for Vec<EnumVariant> {
    fn from(value: EnumPropertyType) -> Self {
        Arc::unwrap_or_clone(value.variants)
            .into_iter()
            .map(|(value, label)| EnumVariant { value, label })
            .collect()
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ScalarPropertyType {
    File,
    F64,
    F32,
    I32,
    U32,
    Bool,
    Color,
    String,
    Path,
    Enum(EnumPropertyType),
}

impl ScalarPropertyType {
    pub(crate) const fn supports_animation(&self) -> bool {
        matches!(
            self,
            Self::F64 | Self::F32 | Self::I32 | Self::U32 | Self::Color | Self::Path
        )
    }

    pub fn allows(&self, value: &ScalarValue) -> bool {
        match (self, value) {
            (Self::File, ScalarValue::File(path)) => path
                .as_ref()
                .is_none_or(|path| !path.as_os_str().is_empty()),
            (Self::F64, ScalarValue::F64(value)) => value.is_finite(),
            (Self::F32, ScalarValue::F32(value)) => value.is_finite(),
            (Self::I32, ScalarValue::I32(_))
            | (Self::U32, ScalarValue::U32(_))
            | (Self::Bool, ScalarValue::Bool(_)) => true,
            (Self::String, ScalarValue::String(value)) => value.len() <= MAX_STRING_BYTES,
            (Self::Path, ScalarValue::Path(data)) => path::valid(data),
            (Self::Color, ScalarValue::Color(values)) => {
                values.iter().all(|value| value.is_finite())
            }
            (Self::Enum(ty), ScalarValue::Enum(value)) => ty.variants.contains_key(value),
            _ => false,
        }
    }

    /// Checked numeric conversion. Integer adjustments round to the nearest integer.
    pub fn value_from_number(&self, value: f64) -> Option<ScalarValue> {
        let (min, max) = self.native_bounds()?;
        if !value.is_finite() || !(min..=max).contains(&value) {
            return None;
        }
        match self {
            Self::F64 => Some(ScalarValue::F64(value)),
            Self::F32 => Some(ScalarValue::F32(value as f32)),
            Self::I32 => Some(ScalarValue::I32(value.round() as i32)),
            Self::U32 => Some(ScalarValue::U32(value.round() as u32)),
            _ => None,
        }
    }

    pub(super) fn native_bounds(&self) -> Option<(f64, f64)> {
        match self {
            Self::F64 => Some((f64::MIN, f64::MAX)),
            Self::F32 => Some((f64::from(f32::MIN), f64::from(f32::MAX))),
            Self::I32 => Some((f64::from(i32::MIN), f64::from(i32::MAX))),
            Self::U32 => Some((0., f64::from(u32::MAX))),
            _ => None,
        }
    }
}

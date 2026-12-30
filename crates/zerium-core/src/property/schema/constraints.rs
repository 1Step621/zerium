//! Numeric range validation, membership, and clamping.

use serde::{Deserialize, Serialize};

use crate::property::{ScalarPropertyType, ScalarValue, SchemaError};

/// Numeric wire bounds use f64 so every i32/u32 endpoint is represented exactly.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PropertyConstraints {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
}

impl PropertyConstraints {
    pub fn is_default(&self) -> bool {
        self.min.is_none() && self.max.is_none()
    }

    pub(super) fn contains(&self, value: &ScalarValue) -> bool {
        self.is_default() || self.constrain(value).as_ref() == Some(value)
    }

    /// The limits in the property's numeric type, returned as f64.
    /// F32 limits round to single precision. Integer limits round inward.
    pub fn bounds(&self, ty: &ScalarPropertyType) -> Option<(f64, f64)> {
        let (native_min, native_max) = ty.native_bounds()?;
        let min = self.min.unwrap_or(native_min);
        let max = self.max.unwrap_or(native_max);

        if let ScalarPropertyType::F64 = ty {
            (min.is_finite() && max.is_finite() && min <= max).then_some((min, max))
        } else if let ScalarPropertyType::F32 = ty {
            if !(native_min <= min && min <= max && max <= native_max) {
                return None;
            }
            Some((f64::from(min as f32), f64::from(max as f32)))
        } else {
            if !min.is_finite() || !max.is_finite() {
                return None;
            }
            let min = min.max(native_min).ceil();
            let max = max.min(native_max).floor();
            if min > max {
                return None;
            }
            Some((min, max))
        }
    }

    /// Apply the bounds using the numeric type of `value`.
    /// An unconstrained value is returned unchanged.
    pub fn constrain(&self, value: &ScalarValue) -> Option<ScalarValue> {
        if self.is_default() {
            return Some(value.clone());
        }
        let ty = match value {
            ScalarValue::F64(number) if number.is_finite() => ScalarPropertyType::F64,
            ScalarValue::F32(number) if number.is_finite() => ScalarPropertyType::F32,
            ScalarValue::I32(_) => ScalarPropertyType::I32,
            ScalarValue::U32(_) => ScalarPropertyType::U32,
            _ => return None,
        };
        let (min, max) = self.bounds(&ty)?;
        ty.value_from_number(value.as_number()?.clamp(min, max))
    }

    pub(crate) fn validate(&self, ty: &ScalarPropertyType) -> Result<(), SchemaError> {
        if self.is_default() || self.bounds(ty).is_some() {
            Ok(())
        } else {
            Err(SchemaError::InvalidConstraints)
        }
    }
}

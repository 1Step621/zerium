//! Scalar values used by editable property rows and animation keys.
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ScalarValue {
    File(Option<PathBuf>),
    F64(f64),
    F32(f32),
    I32(i32),
    U32(u32),
    Enum(u32),
    Bool(bool),
    Color([f32; 4]),
    String(String),
    Path(String),
}

impl PartialEq for ScalarValue {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::File(left), Self::File(right)) => left == right,
            // Scripts and shaders can distinguish negative zero from positive zero.
            (Self::F64(left), Self::F64(right)) => left.to_bits() == right.to_bits(),
            (Self::F32(left), Self::F32(right)) => left.to_bits() == right.to_bits(),
            (Self::I32(left), Self::I32(right)) => left == right,
            (Self::U32(left), Self::U32(right)) | (Self::Enum(left), Self::Enum(right)) => {
                left == right
            }
            (Self::Bool(left), Self::Bool(right)) => left == right,
            (Self::Color(left), Self::Color(right)) => {
                left.map(f32::to_bits) == right.map(f32::to_bits)
            }
            (Self::String(left), Self::String(right)) | (Self::Path(left), Self::Path(right)) => {
                left == right
            }
            _ => false,
        }
    }
}

impl ScalarValue {
    pub fn as_number(&self) -> Option<f64> {
        match self {
            Self::F64(value) => Some(*value),
            Self::F32(value) => Some(f64::from(*value)),
            Self::I32(value) => Some(f64::from(*value)),
            Self::U32(value) => Some(f64::from(*value)),
            _ => None,
        }
    }

    pub const fn as_f32(&self) -> Option<f32> {
        match self {
            Self::F32(value) => Some(*value),
            _ => None,
        }
    }

    pub const fn as_u32(&self) -> Option<u32> {
        match self {
            Self::U32(value) => Some(*value),
            _ => None,
        }
    }

    pub const fn as_enum(&self) -> Option<u32> {
        match self {
            Self::Enum(value) => Some(*value),
            _ => None,
        }
    }

    pub const fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(value) => Some(*value),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(value) => Some(value),
            _ => None,
        }
    }

    pub fn as_path_data(&self) -> Option<&str> {
        if let Self::Path(data) = self {
            Some(data)
        } else {
            None
        }
    }

    pub fn as_file(&self) -> Option<&Path> {
        match self {
            Self::File(path) => path.as_deref(),
            _ => None,
        }
    }

    pub const fn as_color(&self) -> Option<[f32; 4]> {
        match self {
            Self::Color(value) => Some(*value),
            _ => None,
        }
    }

    pub(crate) fn map_file_paths(&mut self, map: &mut impl FnMut(&Path) -> PathBuf) {
        if let Self::File(Some(path)) = self {
            *path = map(path);
        }
    }
}

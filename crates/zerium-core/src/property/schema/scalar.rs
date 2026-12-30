//! Scalar declarations and the settings supported by each type.
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::property::{
    EnumPropertyType, PropertyConstraints, PropertyUi, ScalarPropertyType, ScalarValue, SchemaError,
};

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct ScalarSchema {
    #[serde(default = "enabled", skip_serializing_if = "is_true")]
    scene_bindable: bool,
    #[serde(default, skip_serializing_if = "PropertyUi::is_default")]
    ui: PropertyUi,
    #[serde(flatten)]
    kind: ScalarKind,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Number<T> {
    default: T,
    #[serde(default, skip_serializing_if = "is_false")]
    animatable: bool,
    #[serde(default, skip_serializing_if = "PropertyConstraints::is_default")]
    constraints: PropertyConstraints,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum ScalarKind {
    F64(Number<f64>),
    F32(Number<f32>),
    I32(Number<i32>),
    U32(Number<u32>),
    Color {
        default: [f32; 4],
        #[serde(default, skip_serializing_if = "is_false")]
        animatable: bool,
    },
    Bool {
        default: bool,
    },
    String {
        default: String,
    },
    Path {
        default: String,
        #[serde(default, skip_serializing_if = "is_false")]
        animatable: bool,
    },
    File {
        // Files require an explicit default, including null.
        #[serde(deserialize_with = "Deserialize::deserialize")]
        default: Option<PathBuf>,
    },
    Enum {
        default: u32,
        variants: EnumPropertyType,
    },
}

fn enabled() -> bool {
    true
}

fn is_true(value: &bool) -> bool {
    *value
}

fn is_false(value: &bool) -> bool {
    !*value
}

impl<T: Default> Default for Number<T> {
    fn default() -> Self {
        Self {
            default: T::default(),
            animatable: true,
            constraints: PropertyConstraints::default(),
        }
    }
}

impl ScalarSchema {
    pub(crate) fn for_argument(ty: ScalarPropertyType) -> Self {
        let kind = match ty {
            ScalarPropertyType::F64 => ScalarKind::F64(Number::default()),
            ScalarPropertyType::F32 => ScalarKind::F32(Number::default()),
            ScalarPropertyType::I32 => ScalarKind::I32(Number::default()),
            ScalarPropertyType::U32 => ScalarKind::U32(Number::default()),
            ScalarPropertyType::Color => ScalarKind::Color {
                default: [0., 0., 0., 1.],
                animatable: true,
            },
            ScalarPropertyType::Bool => ScalarKind::Bool { default: false },
            ScalarPropertyType::String => ScalarKind::String {
                default: String::new(),
            },
            ScalarPropertyType::Path => ScalarKind::Path {
                default: String::new(),
                animatable: true,
            },
            ScalarPropertyType::File => ScalarKind::File { default: None },
            ScalarPropertyType::Enum(variants) => ScalarKind::Enum {
                default: *variants.variants().keys().next().expect("nonempty enum"),
                variants,
            },
        };
        Self {
            kind,
            scene_bindable: true,
            ui: PropertyUi::default(),
        }
    }

    pub fn ty(&self) -> ScalarPropertyType {
        match &self.kind {
            ScalarKind::F64(_) => ScalarPropertyType::F64,
            ScalarKind::F32(_) => ScalarPropertyType::F32,
            ScalarKind::I32(_) => ScalarPropertyType::I32,
            ScalarKind::U32(_) => ScalarPropertyType::U32,
            ScalarKind::Bool { .. } => ScalarPropertyType::Bool,
            ScalarKind::Color { .. } => ScalarPropertyType::Color,
            ScalarKind::String { .. } => ScalarPropertyType::String,
            ScalarKind::Path { .. } => ScalarPropertyType::Path,
            ScalarKind::File { .. } => ScalarPropertyType::File,
            ScalarKind::Enum { variants, .. } => ScalarPropertyType::Enum(variants.clone()),
        }
    }

    pub fn default_value(&self) -> ScalarValue {
        match &self.kind {
            ScalarKind::F64(n) => ScalarValue::F64(n.default),
            ScalarKind::F32(n) => ScalarValue::F32(n.default),
            ScalarKind::I32(n) => ScalarValue::I32(n.default),
            ScalarKind::U32(n) => ScalarValue::U32(n.default),
            ScalarKind::Bool { default } => ScalarValue::Bool(*default),
            ScalarKind::Color { default, .. } => ScalarValue::Color(*default),
            ScalarKind::String { default } => ScalarValue::String(default.clone()),
            ScalarKind::Path { default, .. } => ScalarValue::Path(default.clone()),
            ScalarKind::File { default } => ScalarValue::File(default.clone()),
            ScalarKind::Enum { default, .. } => ScalarValue::Enum(*default),
        }
    }

    pub fn ui(&self) -> &PropertyUi {
        &self.ui
    }

    pub(crate) fn has_enum_values(&self, values: &[u32]) -> bool {
        matches!(&self.kind, ScalarKind::Enum { variants, .. } if variants.variants().keys().eq(values))
    }

    pub(crate) fn is_static(&self) -> bool {
        !self.animatable() && !self.scene_bindable()
    }

    pub fn scene_bindable(&self) -> bool {
        self.scene_bindable
    }

    pub fn animatable(&self) -> bool {
        match &self.kind {
            ScalarKind::F64(n) => n.animatable,
            ScalarKind::F32(n) => n.animatable,
            ScalarKind::I32(n) => n.animatable,
            ScalarKind::U32(n) => n.animatable,
            ScalarKind::Color { animatable, .. } | ScalarKind::Path { animatable, .. } => {
                *animatable
            }
            _ => false,
        }
    }

    pub fn constraints(&self) -> &PropertyConstraints {
        const NONE: PropertyConstraints = PropertyConstraints {
            min: None,
            max: None,
        };
        match &self.kind {
            ScalarKind::F64(n) => &n.constraints,
            ScalarKind::F32(n) => &n.constraints,
            ScalarKind::I32(n) => &n.constraints,
            ScalarKind::U32(n) => &n.constraints,
            _ => &NONE,
        }
    }

    /// Scene inputs can be bound in the parent. Their limits apply only after sampling.
    pub(super) fn into_argument_input(mut self) -> (Self, PropertyConstraints) {
        self.scene_bindable = true;
        let limits = match &mut self.kind {
            ScalarKind::F64(n) => std::mem::take(&mut n.constraints),
            ScalarKind::F32(n) => std::mem::take(&mut n.constraints),
            ScalarKind::I32(n) => std::mem::take(&mut n.constraints),
            ScalarKind::U32(n) => std::mem::take(&mut n.constraints),
            _ => PropertyConstraints::default(),
        };
        (self, limits)
    }

    pub(super) fn set_default(&mut self, value: ScalarValue) -> Result<bool, SchemaError> {
        self.validate_default(&value)?;
        if self.default_value() == value {
            return Ok(false);
        }
        match (&mut self.kind, value) {
            (ScalarKind::F64(n), ScalarValue::F64(v)) => n.default = v,
            (ScalarKind::F32(n), ScalarValue::F32(v)) => n.default = v,
            (ScalarKind::I32(n), ScalarValue::I32(v)) => n.default = v,
            (ScalarKind::U32(n), ScalarValue::U32(v)) => n.default = v,
            (ScalarKind::Bool { default }, ScalarValue::Bool(v)) => *default = v,
            (ScalarKind::Color { default, .. }, ScalarValue::Color(v)) => *default = v,
            (ScalarKind::String { default }, ScalarValue::String(v)) => *default = v,
            (ScalarKind::Path { default, .. }, ScalarValue::Path(v)) => *default = v,
            (ScalarKind::File { default }, ScalarValue::File(v)) => *default = v,
            (ScalarKind::Enum { default, .. }, ScalarValue::Enum(v)) => *default = v,
            _ => {
                return Err(SchemaError::DefaultType {
                    expected: self.ty(),
                });
            }
        }
        Ok(true)
    }

    pub(super) fn map_default_file(&mut self, map: impl FnOnce(&Path) -> PathBuf) {
        if let ScalarKind::File {
            default: Some(path),
        } = &mut self.kind
        {
            *path = map(path);
        }
    }

    pub fn accepts(&self, value: &ScalarValue) -> bool {
        self.ty().allows(value) && self.constraints().contains(value)
    }

    pub(super) fn validate(&self) -> Result<(), SchemaError> {
        let ty = self.ty();
        self.constraints().validate(&ty)?;
        self.ui.validate(&ty)?;
        self.validate_default(&self.default_value())
    }

    fn validate_default(&self, value: &ScalarValue) -> Result<(), SchemaError> {
        let ty = self.ty();
        if !ty.allows(value) {
            return Err(SchemaError::DefaultType { expected: ty });
        }
        if !self.constraints().contains(value) {
            return Err(SchemaError::DefaultConstraints);
        }
        Ok(())
    }
}

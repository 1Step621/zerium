//! Shared, bounded Rhai runtime for scene calculations and plugin geometry.
use std::{
    fmt,
    sync::{Arc, OnceLock},
};

use rhai::{AST, Array, Dynamic, Engine, ImmutableString, Scope};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::{
    plugin::ScriptError,
    property::{MAX_STRING_BYTES, ScalarPropertyType, ScalarValue, path},
};

fn engine() -> &'static Engine {
    static ENGINE: OnceLock<Engine> = OnceLock::new();
    ENGINE.get_or_init(|| {
        let mut engine = Engine::new();
        engine.set_max_operations(50_000);
        engine.set_max_expr_depths(64, 64);
        engine.set_max_call_levels(32);
        engine.set_max_array_size(4096);
        engine.set_max_map_size(4096);
        engine.set_max_string_size(16_384);
        engine.disable_symbol("eval");
        engine.on_print(|_| {});
        engine.on_debug(|_, _, _| {});
        engine.register_fn("exp2", |x: f64| x.exp2());
        engine.register_fn("pow", |x: f64, y: f64| x.powf(y));
        engine.register_fn("lerp", |a: f64, b: f64, t: f64| a + (b - a) * t);
        engine.register_fn("clamp", |x: f64, a: f64, b: f64| x.max(a).min(b));
        engine.register_fn("rgba", |r: f64, g: f64, b: f64, a: f64| -> Array {
            [r, g, b, a].into_iter().map(Dynamic::from_float).collect()
        });
        engine.register_type_with_name::<ScriptPath>("Path");
        engine.register_fn("point_at", ScriptPath::point_at);
        crate::plugin::register_script_functions(&mut engine);
        engine
    })
}

struct CompiledScript {
    source: String,
    ast: Result<AST, ScriptError>,
}

/// Source is persisted; compiled code is shared by snapshots and undo history.
/// Invalid code remains editable and produces diagnostics instead of panicking.
#[derive(Clone)]
pub struct Script(Arc<CompiledScript>);

impl Script {
    pub fn new(source: impl Into<String>) -> Self {
        let source = source.into();
        let ast = engine()
            .compile(&source)
            .map_err(|error| ScriptError::Compilation(error.to_string()));
        Self(Arc::new(CompiledScript { source, ast }))
    }

    pub fn source(&self) -> &str {
        &self.0.source
    }

    pub fn validate(&self) -> Result<(), ScriptError> {
        self.0.ast.as_ref().map(|_| ()).map_err(Clone::clone)
    }

    pub fn evaluate(&self, scope: &mut Scope<'_>) -> Result<Dynamic, ScriptError> {
        let ast = self.0.ast.as_ref().map_err(Clone::clone)?;
        engine()
            .eval_ast_with_scope(scope, ast)
            .map_err(|error| ScriptError::Execution(error.to_string()))
    }
}

impl fmt::Debug for Script {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.source().fmt(f)
    }
}

impl PartialEq for Script {
    fn eq(&self, other: &Self) -> bool {
        self.source() == other.source()
    }
}

impl Eq for Script {}

impl Serialize for Script {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.source())
    }
}

impl<'de> Deserialize<'de> for Script {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer).map(Self::new)
    }
}

#[derive(Clone)]
struct ScriptPath(Arc<str>);

impl ScriptPath {
    fn point_at(
        &mut self,
        progress: Dynamic,
        width: Dynamic,
        height: Dynamic,
    ) -> Result<Dynamic, Box<rhai::EvalAltResult>> {
        let [progress, width, height] = [progress, width, height]
            .map(|value| number(&value).map_err(|error| error.to_string()));
        let offset =
            path::offset_at(&self.0, progress?, width?, height?).ok_or("invalid path geometry")?;
        Ok(point(offset.x, offset.y))
    }
}

pub(super) fn point(x: f64, y: f64) -> Dynamic {
    Dynamic::from_map(
        [
            ("x".into(), Dynamic::from_float(x)),
            ("y".into(), Dynamic::from_float(y)),
        ]
        .into_iter()
        .collect(),
    )
}

pub fn to_dynamic(value: &ScalarValue) -> Dynamic {
    match value {
        ScalarValue::F64(x) => Dynamic::from_float(*x),
        ScalarValue::F32(x) => Dynamic::from_float(f64::from(*x)),
        ScalarValue::I32(x) => Dynamic::from_int(i64::from(*x)),
        ScalarValue::U32(x) | ScalarValue::Enum(x) => Dynamic::from_int(i64::from(*x)),
        ScalarValue::Bool(x) => Dynamic::from_bool(*x),
        ScalarValue::String(x) => Dynamic::from(x.clone()),
        ScalarValue::Path(data) => Dynamic::from(ScriptPath(Arc::from(data.as_str()))),
        ScalarValue::Color(x) => Dynamic::from_array(
            x.iter()
                .map(|x| Dynamic::from_float(f64::from(*x)))
                .collect(),
        ),
        ScalarValue::File(Some(path)) => Dynamic::from(path.to_string_lossy().into_owned()),
        ScalarValue::File(None) => Dynamic::UNIT,
    }
}

pub fn number(value: &Dynamic) -> Result<f64, ScriptError> {
    let number = if value.is_int() {
        value.as_int().map(|x| x as f64)
    } else {
        value.as_float()
    }
    .map_err(|_| ScriptError::ExpectedNumber)?;
    if number.is_finite() {
        Ok(number)
    } else {
        Err(ScriptError::NonFinite)
    }
}

pub(crate) fn from_dynamic(
    value: Dynamic,
    ty: &ScalarPropertyType,
) -> Result<ScalarValue, ScriptError> {
    let invalid = || ScriptError::OutputType {
        expected: ty.clone(),
    };
    let result = match ty {
        ScalarPropertyType::F64 => ScalarValue::F64(number(&value)?),
        ScalarPropertyType::F32 => {
            let x = number(&value)? as f32;
            if !x.is_finite() {
                return Err(ScriptError::F32Range);
            }
            ScalarValue::F32(x)
        }
        ScalarPropertyType::I32 => ScalarValue::I32(
            value
                .as_int()
                .ok()
                .and_then(|x| i32::try_from(x).ok())
                .ok_or_else(invalid)?,
        ),
        ScalarPropertyType::U32 => ScalarValue::U32(
            value
                .as_int()
                .ok()
                .and_then(|x| u32::try_from(x).ok())
                .ok_or_else(invalid)?,
        ),
        ScalarPropertyType::Bool => ScalarValue::Bool(value.as_bool().map_err(|_| invalid())?),
        ScalarPropertyType::String => {
            let text = value
                .try_cast::<ImmutableString>()
                .ok_or_else(invalid)?
                .to_string();
            if text.len() > MAX_STRING_BYTES {
                return Err(ScriptError::TextTooLong {
                    max: MAX_STRING_BYTES,
                });
            }
            ScalarValue::String(text)
        }
        ScalarPropertyType::Color => {
            let components = value.try_cast::<Array>().ok_or_else(invalid)?;
            if components.len() != 4 {
                return Err(ScriptError::ColorLength {
                    len: components.len(),
                });
            }
            let mut color = [0.; 4];
            for (output, input) in color.iter_mut().zip(&components) {
                let x = number(input)? as f32;
                if !x.is_finite() {
                    return Err(ScriptError::NonFiniteColor);
                }
                *output = x;
            }
            ScalarValue::Color(color)
        }
        _ => return Err(invalid()),
    };
    Ok(result)
}

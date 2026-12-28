//! Rhai programs returning logical output rectangles or translation vectors.
use std::collections::BTreeMap;

use rhai::{Array, Dynamic, Engine, Map, Scope};
use serde::Deserialize;

use crate::{
    plugin::{
        BoundsError, PluginError,
        script::{Script, number, point, to_dynamic},
    },
    project::SampledProperties,
    property::PropertyCoord,
};

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct OutputBoundsSchema {
    pub script: Script,
}

impl OutputBoundsSchema {
    pub fn evaluate(&self, scope: &mut Scope<'_>) -> Result<[[f64; 2]; 2], BoundsError> {
        let value = self.script.evaluate(scope)?;
        let bounds = value.try_cast::<Map>().ok_or(BoundsError::ExpectedMap)?;
        let min = numbers::<2>(
            bounds
                .get("min")
                .ok_or(BoundsError::MissingField { field: "min" })?,
        )?;
        let max = numbers::<2>(
            bounds
                .get("max")
                .ok_or(BoundsError::MissingField { field: "max" })?,
        )?;
        if (0..2).any(|axis| min[axis] > max[axis]) {
            return Err(BoundsError::InvertedBounds);
        }
        Ok([min, max])
    }

    pub(crate) fn validate(&self, owner: &str, id: &str) -> Result<(), PluginError> {
        self.script.validate().map_err(|error| PluginError::Bounds {
            owner: format!("{owner} '{id}'"),
            source: error.into(),
        })
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct OffsetSchema {
    pub script: Script,
}

impl OffsetSchema {
    pub fn evaluate(&self, scope: &mut Scope<'_>) -> Result<[f64; 2], BoundsError> {
        numbers(&self.script.evaluate(scope)?)
    }
}

pub type ProgramContext = Scope<'static>;

pub fn program_context<'a>(
    rectangles: impl IntoIterator<Item = (&'a str, [f64; 2], [f64; 2])>,
    values: &SampledProperties,
    overrides: &BTreeMap<String, f64>,
) -> ProgramContext {
    let mut scope = Scope::new();
    let mut images = Map::new();
    for (name, min, max) in rectangles {
        let rectangle = Dynamic::from_map(
            [
                ("min".into(), point(min[0], min[1])),
                ("max".into(), point(max[0], max[1])),
                (
                    "center".into(),
                    point((min[0] + max[0]) * 0.5, (min[1] + max[1]) * 0.5),
                ),
                ("size".into(), point(max[0] - min[0], max[1] - min[1])),
            ]
            .into_iter()
            .collect(),
        );
        if let Some(id) = name.strip_prefix("images::") {
            images.insert(id.into(), rectangle);
        } else {
            scope.push_constant_dynamic(name.to_owned(), rectangle);
        }
    }
    scope.push_constant("images", images);
    scope.push_constant("p", values.clone());
    scope.push_constant(
        "o",
        overrides
            .iter()
            .map(|(id, value)| (id.as_str().into(), Dynamic::from_float(*value)))
            .collect::<Map>(),
    );
    scope
}

pub(crate) fn register_functions(engine: &mut Engine) {
    type ScriptResult<T> = Result<T, Box<rhai::EvalAltResult>>;

    fn index(value: rhai::INT) -> ScriptResult<usize> {
        usize::try_from(value).map_err(|_| "property index is out of range".into())
    }

    engine.register_type_with_name::<SampledProperties>("Properties");
    engine.register_fn(
        "get",
        |values: &mut SampledProperties, id: &str| -> ScriptResult<Dynamic> {
            values
                .get(id)
                .map(to_dynamic)
                .ok_or_else(|| format!("missing scalar property '{id}'").into())
        },
    );
    engine.register_fn(
        "get",
        |values: &mut SampledProperties,
         id: &str,
         element: rhai::INT,
         component: rhai::INT|
         -> ScriptResult<Dynamic> {
            let coord = PropertyCoord::new(index(element)?, index(component)?);
            values
                .get_at(id, coord)
                .map(to_dynamic)
                .ok_or_else(|| format!("missing scalar at '{id}' {coord:?}").into())
        },
    );
    engine.register_fn(
        "array_len",
        |values: &mut SampledProperties, id: &str| -> ScriptResult<rhai::INT> {
            values
                .array_len(id)
                .and_then(|length| rhai::INT::try_from(length).ok())
                .ok_or_else(|| format!("missing array property '{id}'").into())
        },
    );
    engine.register_fn(
        "projected_rect",
        |min: Dynamic,
         max: Dynamic,
         rotation: Dynamic,
         center: Dynamic,
         focal: Dynamic,
         near: Dynamic|
         -> Result<Map, Box<rhai::EvalAltResult>> {
            projected_rect(
                numbers(&min).map_err(|error| error.to_string())?,
                numbers(&max).map_err(|error| error.to_string())?,
                numbers(&rotation).map_err(|error| error.to_string())?,
                numbers(&center).map_err(|error| error.to_string())?,
                number(&focal).map_err(|error| error.to_string())?,
                number(&near).map_err(|error| error.to_string())?,
            )
            .map(|[min, max]| {
                [
                    (
                        "min".into(),
                        Dynamic::from_array(min.into_iter().map(Dynamic::from_float).collect()),
                    ),
                    (
                        "max".into(),
                        Dynamic::from_array(max.into_iter().map(Dynamic::from_float).collect()),
                    ),
                ]
                .into_iter()
                .collect()
            })
            .map_err(|error| error.to_string().into())
        },
    );
    engine.register_fn(
        "placement_center",
        |position: Dynamic,
         size: Dynamic,
         origin: Dynamic|
         -> Result<f64, Box<rhai::EvalAltResult>> {
            let position = number(&position).map_err(|error| error.to_string())?;
            let size = number(&size).map_err(|error| error.to_string())?;
            let origin = number(&origin).map_err(|error| error.to_string())?;
            if !(0. ..=2.).contains(&origin) || origin.fract() != 0. {
                return Err("placement origin must be an integer in 0..=2".into());
            }
            Ok(position + (1. - origin) * size * 0.5)
        },
    );
}

fn numbers<const N: usize>(value: &Dynamic) -> Result<[f64; N], BoundsError> {
    let values = value
        .clone()
        .try_cast::<Array>()
        .ok_or(BoundsError::ExpectedArray)?;
    if values.len() != N {
        return Err(BoundsError::ComponentCount {
            expected: N,
            actual: values.len(),
        });
    }
    let mut result = [0.; N];
    for (output, input) in result.iter_mut().zip(&values) {
        *output = number(input)?;
    }
    Ok(result)
}

fn projected_rect(
    min: [f64; 2],
    max: [f64; 2],
    rotation: [f64; 3],
    center: [f64; 2],
    focal: f64,
    near_ratio: f64,
) -> Result<[[f64; 2]; 2], BoundsError> {
    let near = focal * near_ratio;
    if (0..2).any(|axis| min[axis] > max[axis]) {
        return Err(BoundsError::ProjectionOrder);
    }

    if focal <= 0.0 || near_ratio <= 0.0 || !near.is_finite() || near <= 0.0 {
        return Err(BoundsError::InvalidDepth);
    }

    let [(sx, cx), (sy, cy), (sz, cz)] = rotation.map(|angle| angle.to_radians().sin_cos());
    // First two columns of Rz * Ry * Rx, matching the shader's z=0 plane.
    let columns = [
        [cz * cy, sz * cy, -sy],
        [cz * sy * sx - sz * cx, sz * sy * sx + cz * cx, cy * sx],
    ];
    let vertices = [
        [min[0], min[1]],
        [max[0], min[1]],
        [max[0], max[1]],
        [min[0], max[1]],
    ]
    .map(|point| {
        let [x, y] = [point[0] - center[0], point[1] - center[1]];
        [
            columns[0][0] * x + columns[1][0] * y,
            columns[0][1] * x + columns[1][1] * y,
            focal + columns[0][2] * x + columns[1][2] * y,
        ]
    });

    if vertices.iter().flatten().any(|value| !value.is_finite()) {
        return Err(BoundsError::NonFiniteVertices);
    }

    let mut bounds = [[f64::INFINITY; 2], [f64::NEG_INFINITY; 2]];
    let mut visible = false;
    let mut include = |vertex: [f64; 3]| -> Result<(), BoundsError> {
        for axis in 0..2 {
            let position = center[axis] + (focal / vertex[2]) * vertex[axis];
            if !position.is_finite() {
                return Err(BoundsError::NonFiniteProjection);
            }

            bounds[0][axis] = bounds[0][axis].min(position);
            bounds[1][axis] = bounds[1][axis].max(position);
        }

        visible = true;
        Ok(())
    };

    let mut previous = vertices[3];
    for current in vertices {
        if (previous[2] >= near) != (current[2] >= near) {
            let depth_delta = current[2] - previous[2];
            if !depth_delta.is_finite() {
                return Err(BoundsError::NonFiniteEdge);
            }

            let fraction = (near - previous[2]) / depth_delta;
            include([
                previous[0] + fraction * (current[0] - previous[0]),
                previous[1] + fraction * (current[1] - previous[1]),
                near,
            ])?;
        }

        if current[2] >= near {
            include(current)?;
        }

        previous = current;
    }

    Ok(if visible { bounds } else { [center, center] })
}

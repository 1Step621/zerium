//! Effect pass declarations.

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::{
    plugin::{
        PluginError, ShaderSchema,
        schema::{
            validate_shader_module,
            validation::{PropertyReferences, validate_wgsl_identifier},
        },
    },
    project::SampledProperties,
    property::{PropertySchema, ScalarPropertyType, ScalarValue},
    time::{Frame, FrameRate, Time},
};

const MAX_TEMPORAL_SAMPLES: u32 = 32;

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum EffectPassSchema {
    Render {
        shader: ShaderSchema,
        bounds: crate::plugin::OutputBoundsSchema,
        #[serde(default)]
        overrides: BTreeMap<String, f64>,
    },
    Compute {
        shader: ComputeShaderSchema,
        bounds: crate::plugin::OutputBoundsSchema,
        #[serde(default = "default_compute_dispatch")]
        dispatch: [ComputeDispatchDimension; 3],
        #[serde(default)]
        overrides: BTreeMap<String, f64>,
    },
    /// Place the upstream image without allocating a new raster.
    Translate { offset: crate::plugin::OffsetSchema },
    /// Forward one upstream image without a shader or an intermediate texture.
    Sample { sampling: SampleTimeSchema },
    Temporal {
        sampling: TemporalSamplingSchema,
        reducer: ShaderSchema,
        bounds: crate::plugin::OutputBoundsSchema,
        #[serde(default)]
        overrides: BTreeMap<String, f64>,
    },
}

impl EffectPassSchema {
    pub fn bounds(&self) -> Option<&crate::plugin::OutputBoundsSchema> {
        match self {
            Self::Render { bounds, .. }
            | Self::Compute { bounds, .. }
            | Self::Temporal { bounds, .. } => Some(bounds),
            Self::Sample { .. } | Self::Translate { .. } => None,
        }
    }

    pub fn overrides(&self) -> Option<&BTreeMap<String, f64>> {
        match self {
            Self::Render { overrides, .. }
            | Self::Compute { overrides, .. }
            | Self::Temporal { overrides, .. } => Some(overrides),
            Self::Sample { .. } | Self::Translate { .. } => None,
        }
    }

    pub fn shader_module(&self) -> Option<&str> {
        match self {
            Self::Render { shader, .. } => Some(shader.module()),
            Self::Compute { shader, .. } => Some(shader.module()),
            Self::Temporal { reducer, .. } => Some(reducer.module()),
            Self::Sample { .. } | Self::Translate { .. } => None,
        }
    }

    pub(crate) fn validate(
        &self,
        effect_id: &str,
        properties: &[PropertySchema],
        pass_index: usize,
    ) -> Result<(), PluginError> {
        if let Self::Render {
            bounds, overrides, ..
        }
        | Self::Compute {
            bounds, overrides, ..
        }
        | Self::Temporal {
            bounds, overrides, ..
        } = self
        {
            bounds.validate("effect pass", effect_id)?;
            for (key, value) in overrides {
                if key.parse::<u16>().is_err() {
                    validate_wgsl_identifier("pipeline override", key)?;
                }
                if !value.is_finite() {
                    return Err(PluginError::InvalidDefinition(format!(
                        "effect '{effect_id}' pass {pass_index} override '{key}' must be finite"
                    )));
                }
            }
        }
        if let Self::Sample { .. } | Self::Temporal { .. } = self
            && pass_index != 0
        {
            return Err(PluginError::InvalidDefinition(format!(
                "effect '{effect_id}' sampling pass must be first"
            )));
        }

        match self {
            Self::Translate { offset } => {
                offset.script.validate().map_err(|error| {
                    PluginError::InvalidDefinition(format!(
                        "effect '{effect_id}' pass {pass_index} invalid translation: {error}"
                    ))
                })?;
            }
            Self::Sample { sampling, .. } => sampling.validate(effect_id, properties)?,
            Self::Render { shader, .. } => {
                shader.validate("render effect pass", effect_id)?;
            }
            Self::Compute { shader, .. } => {
                validate_shader_module("compute effect pass", effect_id, &shader.module)?;
                validate_wgsl_identifier("compute entry", &shader.entry)?;
            }
            Self::Temporal {
                sampling, reducer, ..
            } => {
                sampling.validate(effect_id, properties)?;
                reducer.validate("temporal effect pass", effect_id)?;
            }
        }

        Ok(())
    }
}

/// Selects source times independently of the shader that combines them.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum TemporalSamplingSchema {
    Range {
        sample_count: String,
        start_offset: String,
        end_offset: String,
    },
    Offsets {
        offsets: String,
    },
}

/// A single source time in the owner's local clock.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum SampleTimeSchema {
    Offset { offset: String },
    Progress { progress: String },
}

impl SampleTimeSchema {
    fn validate(&self, effect_id: &str, properties: &[PropertySchema]) -> Result<(), PluginError> {
        let id = match self {
            Self::Offset { offset } => offset,
            Self::Progress { progress } => progress,
        };
        let context = format!("effect '{effect_id}' sample");
        PropertyReferences::new(&context, properties)
            .scalar(id, ScalarPropertyType::F32)
            .map(|_| ())
    }

    pub fn sample_time(
        &self,
        values: &SampledProperties,
        local_time: Time,
        duration: Frame,
        rate: FrameRate,
    ) -> Option<Time> {
        let id = match self {
            Self::Offset { offset } => offset,
            Self::Progress { progress } => progress,
        };
        let value = values.get(id)?.as_f32()?;
        if !value.is_finite() {
            return None;
        }
        Some(match self {
            Self::Offset { .. } => {
                local_time + Time::from_frame(Frame::ONE, rate) * f64::from(value)
            }
            Self::Progress { .. } => {
                Time::from_frame(duration - Frame::ONE, rate) * f64::from(value.clamp(0., 1.))
            }
        })
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ComputeShaderSchema {
    module: String,
    #[serde(default = "default_compute_entry")]
    entry: String,
}

impl ComputeShaderSchema {
    pub fn module(&self) -> &str {
        &self.module
    }

    pub fn entry(&self) -> &str {
        &self.entry
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum ComputeDispatchDimension {
    Width,
    Height,
    MaxDimension,
    One,
}

fn default_compute_dispatch() -> [ComputeDispatchDimension; 3] {
    [
        ComputeDispatchDimension::Width,
        ComputeDispatchDimension::Height,
        ComputeDispatchDimension::One,
    ]
}

fn default_compute_entry() -> String {
    "compute_main".to_owned()
}

impl TemporalSamplingSchema {
    fn validate(&self, effect_id: &str, properties: &[PropertySchema]) -> Result<(), PluginError> {
        let context = format!("effect '{effect_id}' temporal");
        let references = PropertyReferences::new(&context, properties);

        match self {
            Self::Range {
                sample_count,
                start_offset,
                end_offset,
            } => {
                let count = references.scalar(sample_count, ScalarPropertyType::U32)?;
                references.scalar(start_offset, ScalarPropertyType::F32)?;
                references.scalar(end_offset, ScalarPropertyType::F32)?;
                let constraints = count
                    .single_scalar()
                    .expect("validated scalar sample count")
                    .constraints();
                if !constraints.min.is_some_and(|min| min >= 1.)
                    || !constraints
                        .max
                        .is_some_and(|max| max <= f64::from(MAX_TEMPORAL_SAMPLES))
                {
                    return Err(PluginError::InvalidDefinition(format!(
                        "effect '{}' temporal sample count must be constrained to 1..={MAX_TEMPORAL_SAMPLES}",
                        effect_id
                    )));
                }
            }

            Self::Offsets { offsets } => {
                references.check(
                    offsets,
                    &format!("a nonempty f32 array with at most {MAX_TEMPORAL_SAMPLES} entries"),
                    |property| {
                        property.array_bounds().is_some_and(|bounds| {
                            *bounds.start() > 0 && *bounds.end() <= MAX_TEMPORAL_SAMPLES as usize
                        }) && property
                            .scalar_element()
                            .is_some_and(|scalar| scalar.ty() == ScalarPropertyType::F32)
                    },
                )?;
            }
        }

        Ok(())
    }

    /// Resolve absolute item-local source times at the consuming effect's clock.
    pub fn sample_times(
        &self,
        values: &SampledProperties,
        local_time: Time,
        rate: FrameRate,
    ) -> Option<Vec<Time>> {
        let frame_time = Time::from_frame(Frame::ONE, rate);
        match self {
            Self::Range {
                sample_count,
                start_offset,
                end_offset,
            } => {
                let count = values.get(sample_count)?.as_u32()?;
                let start = values.get(start_offset)?.as_f32()?;
                let end = values.get(end_offset)?.as_f32()?;
                if !start.is_finite() || !end.is_finite() {
                    return None;
                }

                let count = count.clamp(1, MAX_TEMPORAL_SAMPLES);
                let start = frame_time * f64::from(start);
                let end = frame_time * f64::from(end);
                Some(
                    (0..count)
                        .map(|index| {
                            local_time
                                + start
                                    .interpolate(end, (f64::from(index) + 0.5) / f64::from(count))
                        })
                        .collect(),
                )
            }

            Self::Offsets { offsets } => values
                .scalar_array(offsets)?
                .into_iter()
                .map(|element| match element {
                    ScalarValue::F32(value) if value.is_finite() => {
                        Some(local_time + frame_time * f64::from(*value))
                    }
                    _ => None,
                })
                .collect(),
        }
    }
}

//! Sampling belongs to an upstream input, independently of how its images are consumed.
use rhai::{Array, Scope};
use serde::Deserialize;

use crate::{
    plugin::{
        PluginError, ScriptError,
        schema::validation::PropertyReferences,
        script::{Script, number},
    },
    project::SampledProperties,
    property::{PropertySchema, ScalarPropertyType},
    time::{Frame, FrameRate, Time},
};

/// A single source time in the owner's local clock.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum SampleTimeSchema {
    Offset { offset: String },
    Progress { progress: String },
}

impl SampleTimeSchema {
    pub(super) fn validate(
        &self,
        effect_id: &str,
        properties: &[PropertySchema],
    ) -> Result<(), PluginError> {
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

/// Ordered frame offsets from the consuming item's local time.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SampleOffsets {
    pub script: Script,
}

impl SampleOffsets {
    pub fn evaluate(
        &self,
        values: &SampledProperties,
        local_time: Time,
        duration: Frame,
        rate: FrameRate,
    ) -> Result<Vec<f64>, ScriptError> {
        let mut scope = Scope::new();
        scope.push_constant("p", values.clone());
        scope.push_constant("frame", local_time.frames(rate));
        scope.push_constant("duration", duration.get() as f64);
        scope.push_constant("fps", rate.fps());
        let offsets = self
            .script
            .evaluate(&mut scope)?
            .try_cast::<Array>()
            .filter(|offsets| !offsets.is_empty())
            .ok_or_else(|| {
                ScriptError::Execution(
                    "samples must return a nonempty array of frame offsets".into(),
                )
            })?;
        offsets
            .iter()
            .map(|value| {
                let offset = number(value)?;
                if !(offset as f32).is_finite() {
                    return Err(ScriptError::F32Range);
                }
                Ok(offset)
            })
            .collect()
    }
}

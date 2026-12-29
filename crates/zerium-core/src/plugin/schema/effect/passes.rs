//! Effect pass declarations.

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::plugin::{
    OffsetSchema, OutputBoundsSchema, PluginError, ShaderSchema,
    schema::{validate_shader_module, validation::validate_wgsl_identifier},
};

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum EffectPassSchema {
    Render {
        input: Option<String>,
        shader: ShaderSchema,
        bounds: OutputBoundsSchema,
        #[serde(default)]
        overrides: BTreeMap<String, f64>,
    },
    Compute {
        input: Option<String>,
        shader: ComputeShaderSchema,
        bounds: OutputBoundsSchema,
        #[serde(default = "default_compute_dispatch")]
        dispatch: [ComputeDispatchDimension; 3],
        #[serde(default)]
        overrides: BTreeMap<String, f64>,
    },
    /// Place the upstream image without allocating a new raster.
    Translate {
        input: Option<String>,
        offset: OffsetSchema,
    },
    Reduce {
        input: String,
        shader: ShaderSchema,
        bounds: OutputBoundsSchema,
        #[serde(default)]
        overrides: BTreeMap<String, f64>,
    },
}

impl EffectPassSchema {
    pub fn input(&self) -> Option<&str> {
        match self {
            Self::Render { input, .. }
            | Self::Compute { input, .. }
            | Self::Translate { input, .. } => input.as_deref(),
            Self::Reduce { input, .. } => Some(input),
        }
    }

    pub fn bounds(&self) -> Option<&OutputBoundsSchema> {
        match self {
            Self::Render { bounds, .. }
            | Self::Compute { bounds, .. }
            | Self::Reduce { bounds, .. } => Some(bounds),
            Self::Translate { .. } => None,
        }
    }

    pub fn overrides(&self) -> Option<&BTreeMap<String, f64>> {
        match self {
            Self::Render { overrides, .. }
            | Self::Compute { overrides, .. }
            | Self::Reduce { overrides, .. } => Some(overrides),
            Self::Translate { .. } => None,
        }
    }

    pub fn shader_module(&self) -> Option<&str> {
        match self {
            Self::Render { shader, .. } | Self::Reduce { shader, .. } => Some(shader.module()),
            Self::Compute { shader, .. } => Some(shader.module()),

            Self::Translate { .. } => None,
        }
    }

    pub(crate) fn validate(&self, effect_id: &str, pass_index: usize) -> Result<(), PluginError> {
        if let Some(bounds) = self.bounds() {
            bounds.validate("effect pass", effect_id)?;
        }
        if let Some(overrides) = self.overrides() {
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
        match self {
            Self::Translate { offset, .. } => {
                offset.script.validate().map_err(|error| {
                    PluginError::InvalidDefinition(format!(
                        "effect '{effect_id}' pass {pass_index} invalid translation: {error}"
                    ))
                })?;
            }

            Self::Render { shader, .. } | Self::Reduce { shader, .. } => {
                shader.validate("render effect pass", effect_id)?;
            }
            Self::Compute { shader, .. } => {
                validate_shader_module("compute effect pass", effect_id, &shader.module)?;
                validate_wgsl_identifier("compute entry", &shader.entry)?;
            }
        }

        Ok(())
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

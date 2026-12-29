//! Effect schemas, render passes, and temporal sampling.
use serde::Deserialize;

use self::passes::EffectPassSchema;
use crate::{
    localized_text::LocalizedText,
    plugin::{
        PluginError,
        abi::PropertyLayout,
        schema::{
            capability::{TextureInput, validate_texture_inputs},
            editor::{EditorCapability, validate_editors},
            validation::validate_catalog_entry,
        },
    },
    property::PropertySchema,
};

pub(crate) mod passes;
mod persistence;

#[derive(Clone, Debug, PartialEq)]
pub struct EffectSchema {
    id: String,
    label: LocalizedText,
    icon: String,
    category: EffectCategory,
    tags: Vec<String>,
    render: EffectRenderSchema,
    editor: Vec<EditorCapability>,
    property_layout: PropertyLayout,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct EffectRenderSchema {
    #[serde(default = "default_effect_render_scale")]
    scale: u32,
    #[serde(default)]
    inputs: Vec<TextureInput>,
    #[serde(default)]
    passes: Vec<EffectPassSchema>,
    output: Option<String>,
}

impl EffectRenderSchema {
    pub fn scale(&self) -> u32 {
        self.scale
    }

    pub fn output(&self) -> Option<&str> {
        self.output.as_deref()
    }

    pub fn passes(&self) -> &[EffectPassSchema] {
        &self.passes
    }

    fn validate(&self, id: &str, properties: &[PropertySchema]) -> Result<(), PluginError> {
        validate_texture_inputs("effect", id, properties, &self.inputs)?;
        if !(1..=4).contains(&self.scale) {
            return Err(PluginError::InvalidDefinition(format!(
                "effect '{}' render.scale must be between 1 and 4",
                id
            )));
        }

        let check_input = |name: &str, sequence: bool| {
            if self
                .inputs
                .iter()
                .any(|input| input.id() == name && input.is_sequence() == sequence)
            {
                Ok(())
            } else {
                let kind = if sequence {
                    "image sequence"
                } else {
                    "single image"
                };
                Err(PluginError::InvalidDefinition(format!(
                    "effect '{id}' requires a {kind} input named '{name}'"
                )))
            }
        };
        if let Some(output) = self.output() {
            check_input(output, false)?;
        }
        if self.passes.is_empty() != self.output.is_some() {
            return Err(PluginError::InvalidDefinition(format!(
                "effect '{id}' requires either passes or a named output"
            )));
        }
        for (pass_index, pass) in self.passes.iter().enumerate() {
            if let Some(input) = pass.input() {
                check_input(input, matches!(pass, EffectPassSchema::Reduce { .. }))?;
            }
            pass.validate(id, pass_index)?;
        }
        Ok(())
    }
}

const fn default_effect_render_scale() -> u32 {
    1
}

impl EffectSchema {
    pub fn render(&self) -> &EffectRenderSchema {
        &self.render
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn label(&self) -> &str {
        self.label.resolve()
    }

    pub fn icon(&self) -> &str {
        &self.icon
    }

    pub fn category(&self) -> EffectCategory {
        self.category
    }

    pub fn tags(&self) -> &[String] {
        &self.tags
    }

    pub fn editor(&self) -> &[EditorCapability] {
        &self.editor
    }

    pub fn properties(&self) -> &[PropertySchema] {
        self.property_layout.properties()
    }

    pub fn inputs(&self) -> &[TextureInput] {
        &self.render.inputs
    }

    pub fn media_sources(&self) -> Vec<crate::media::MediaSource<'_>> {
        self.render
            .inputs
            .iter()
            .filter_map(TextureInput::media_source)
            .collect()
    }

    pub fn property_layout(&self) -> &PropertyLayout {
        &self.property_layout
    }

    pub(crate) fn validate(&self) -> Result<(), PluginError> {
        validate_catalog_entry("effect", &self.id, &self.label, &self.icon, &self.tags)?;
        validate_editors("effect", &self.id, self.properties(), &self.editor)?;

        self.render.validate(&self.id, self.properties())?;
        Ok(())
    }

    pub fn property(&self, id: &str) -> Option<&PropertySchema> {
        self.properties()
            .iter()
            .find(|property| property.id() == id)
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum EffectCategory {
    Transform,
    Distortion,
    Color,
    Fill,
    Blur,
    Light,
    Texture,
    Mask,
    Transition,
    Time,
    Other,
}

impl EffectCategory {
    pub const fn id(self) -> &'static str {
        match self {
            Self::Transform => "transform",
            Self::Distortion => "distortion",
            Self::Color => "color",
            Self::Fill => "fill",
            Self::Blur => "blur",
            Self::Light => "light",
            Self::Texture => "texture",
            Self::Mask => "mask",
            Self::Transition => "transition",
            Self::Time => "time",
            Self::Other => "other",
        }
    }
}

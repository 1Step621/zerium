//! Item schemas and their runtime property ABI.
use std::collections::HashSet;

use serde::Deserialize;

use crate::{
    localized_text::LocalizedText,
    plugin::{
        ItemPlaybackSchema, OutputBoundsSchema, PluginError,
        abi::PropertyLayout,
        schema::{
            ShaderSchema,
            capability::{AudioCapability, TextureInput, validate_texture_inputs},
            editor::{EditorCapability, validate_editors},
            validation::validate_catalog_entry,
        },
    },
    property::{PropertySchema, ScalarPropertyType},
};

mod persistence;
pub(crate) mod playback;

#[derive(Clone, Debug, PartialEq)]
pub struct ItemSchema {
    id: String,
    label: LocalizedText,
    category: ItemCategory,
    tags: Vec<String>,
    icon: String,
    render: Option<ItemRenderSchema>,
    audio: Vec<AudioCapability>,
    playback: Option<ItemPlaybackSchema>,
    editor: Vec<EditorCapability>,
    properties: Vec<PropertySchema>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ItemRenderSchema {
    shader: ShaderSchema,
    vertex_count: u32,
    bounds: OutputBoundsSchema,
    inputs: Vec<TextureInput>,
    property_layout: PropertyLayout,
}

impl ItemRenderSchema {
    pub fn shader(&self) -> &ShaderSchema {
        &self.shader
    }

    pub fn vertex_count(&self) -> u32 {
        self.vertex_count
    }

    pub fn bounds(&self) -> &OutputBoundsSchema {
        &self.bounds
    }

    fn validate(&self, id: &str) -> Result<(), PluginError> {
        self.bounds.validate("item", id)?;
        validate_texture_inputs("item", id, self.property_layout.properties(), &self.inputs)?;
        self.shader.validate("item", id)?;

        if self.vertex_count == 0 {
            return Err(PluginError::InvalidDefinition(format!(
                "item '{}' vertex count must be non-zero",
                id
            )));
        }

        Ok(())
    }

    pub fn property_layout(&self) -> &PropertyLayout {
        &self.property_layout
    }
}

impl ItemSchema {
    pub fn render(&self) -> Option<&ItemRenderSchema> {
        self.render.as_ref()
    }

    pub fn inputs(&self) -> &[TextureInput] {
        self.render
            .as_ref()
            .map_or(&[], |render| render.inputs.as_slice())
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn label(&self) -> &str {
        self.label.resolve()
    }

    pub fn category(&self) -> ItemCategory {
        self.category
    }

    pub fn tags(&self) -> &[String] {
        &self.tags
    }

    pub fn icon(&self) -> &str {
        &self.icon
    }

    pub fn properties(&self) -> &[PropertySchema] {
        &self.properties
    }

    pub fn playback(&self) -> Option<&ItemPlaybackSchema> {
        self.playback.as_ref()
    }

    pub fn import_property(&self, path: &std::path::Path) -> Option<&PropertySchema> {
        self.properties().iter().find(|property| {
            property.single_scalar().is_some_and(|scalar| {
                scalar.ty() == ScalarPropertyType::File && scalar.ui().matches_file(path)
            })
        })
    }

    pub fn audio(&self) -> &[AudioCapability] {
        &self.audio
    }

    pub fn audio_input(&self, id: &str) -> Option<&AudioCapability> {
        self.audio.iter().find(|input| input.id() == id)
    }

    pub fn file_property(&self, id: &str) -> Option<&PropertySchema> {
        self.property(id).filter(|property| {
            property
                .single_scalar()
                .is_some_and(|scalar| scalar.ty() == ScalarPropertyType::File)
        })
    }

    pub(crate) fn validate(&self) -> Result<(), PluginError> {
        validate_catalog_entry("item", &self.id, &self.label, &self.icon, &self.tags)?;
        crate::plugin::schema::validation::validate_unique_ids(
            "item property",
            self.properties().iter().map(PropertySchema::id),
        )?;
        for property in self.properties() {
            crate::plugin::schema::validation::validate_wgsl_identifier("property", property.id())?;
        }
        if let Some(render) = &self.render {
            render.validate(&self.id)?;
        }

        validate_editors("item", &self.id, self.properties(), &self.editor)?;
        if let Some(playback) = self.playback() {
            playback.validate(self)?;
        }

        if self.render.is_none() && self.audio.is_empty() && self.editor.is_empty() {
            return Err(PluginError::InvalidDefinition(format!(
                "item '{}' must define render, audio, or editor behavior",
                self.id
            )));
        }

        let mut audio_inputs = HashSet::new();
        for input in &self.audio {
            input.validate(&self.id, self.properties())?;

            if !audio_inputs.insert(input.id()) {
                return Err(PluginError::InvalidDefinition(format!(
                    "item '{}' has duplicate audio input '{}'",
                    self.id,
                    input.id()
                )));
            }
        }

        Ok(())
    }

    pub fn media_sources(&self) -> Vec<crate::media::MediaSource<'_>> {
        self.inputs()
            .iter()
            .filter_map(TextureInput::media_source)
            .chain(self.audio.iter().map(AudioCapability::media_source))
            .collect()
    }

    pub fn property(&self, id: &str) -> Option<&PropertySchema> {
        self.properties()
            .iter()
            .find(|property| property.id() == id)
    }

    pub fn editor(&self) -> &[EditorCapability] {
        &self.editor
    }

    pub fn size_property(&self) -> Option<&PropertySchema> {
        let property = self.editor.iter().find_map(|editor| match editor {
            EditorCapability::Size { property, .. } => Some(property),
            _ => None,
        })?;
        self.property(property)
    }

    pub fn label_property(&self) -> Option<&PropertySchema> {
        let property = self.editor.iter().find_map(|editor| match editor {
            EditorCapability::Label { property } => Some(property),
            _ => None,
        })?;
        self.property(property)
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum ItemCategory {
    Shape,
    Text,
    Media,
    Scene,
    Other,
}

impl ItemCategory {
    pub const fn id(self) -> &'static str {
        match self {
            Self::Shape => "shape",
            Self::Text => "text",
            Self::Media => "media",
            Self::Scene => "scene",
            Self::Other => "other",
        }
    }
}

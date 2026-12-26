//! Item declarations and reconstruction of the derived render property layout.
use serde::{Deserialize, Deserializer, de::Error as _};

use crate::{
    localized_text::LocalizedText,
    plugin::{
        ItemPlaybackSchema, OutputBoundsSchema, PluginError,
        abi::PropertyLayout,
        schema::{
            ShaderSchema,
            capability::{AudioCapability, TextureInput},
            editor::EditorCapability,
            item::{ItemCategory, ItemRenderSchema, ItemSchema},
        },
    },
    property::PropertySchema,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ItemRenderDeclaration {
    shader: ShaderSchema,
    #[serde(default = "default_vertex_count")]
    vertex_count: u32,
    bounds: OutputBoundsSchema,
    #[serde(default)]
    inputs: Vec<TextureInput>,
    properties: Vec<String>,
}

impl ItemRenderDeclaration {
    fn compile(
        self,
        id: &str,
        properties: &[PropertySchema],
    ) -> Result<ItemRenderSchema, PluginError> {
        let properties = self
            .properties
            .iter()
            .map(|name| {
                properties
                    .iter()
                    .find(|property| property.id() == name)
                    .cloned()
                    .ok_or_else(|| {
                        PluginError::InvalidDefinition(format!(
                            "item '{id}' render references missing property '{name}'"
                        ))
                    })
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(ItemRenderSchema {
            shader: self.shader,
            vertex_count: self.vertex_count,
            bounds: self.bounds,
            inputs: self.inputs,
            property_layout: PropertyLayout::compile("item render", id, properties)?,
        })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ItemDeclaration {
    #[serde(rename = "$schema")]
    _schema: Option<String>,
    id: String,
    label: LocalizedText,
    category: ItemCategory,
    #[serde(default)]
    tags: Vec<String>,
    icon: String,
    #[serde(default)]
    render: Option<ItemRenderDeclaration>,
    #[serde(default)]
    audio: Vec<AudioCapability>,
    #[serde(default)]
    playback: Option<ItemPlaybackSchema>,
    #[serde(default)]
    editor: Vec<EditorCapability>,
    #[serde(default)]
    properties: Vec<PropertySchema>,
}

impl<'de> Deserialize<'de> for ItemSchema {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let declaration = ItemDeclaration::deserialize(deserializer)?;
        let render = declaration
            .render
            .map(|render| render.compile(&declaration.id, &declaration.properties))
            .transpose()
            .map_err(D::Error::custom)?;
        let schema = Self {
            id: declaration.id,
            label: declaration.label,
            category: declaration.category,
            tags: declaration.tags,
            icon: declaration.icon,
            render,
            audio: declaration.audio,
            playback: declaration.playback,
            editor: declaration.editor,
            properties: declaration.properties,
        };
        schema.validate().map_err(D::Error::custom)?;
        Ok(schema)
    }
}

const fn default_vertex_count() -> u32 {
    6
}

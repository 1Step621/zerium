//! Effect declarations and reconstruction of their derived property layout.
use serde::{Deserialize, Deserializer, de::Error as _};

use crate::{
    localized_text::LocalizedText,
    plugin::{
        abi::PropertyLayout,
        schema::{
            editor::EditorCapability,
            effect::{EffectCategory, EffectRenderSchema, EffectSchema},
        },
    },
    property::PropertySchema,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EffectDeclaration {
    #[serde(rename = "$schema")]
    _schema: Option<String>,
    id: String,
    label: LocalizedText,
    icon: String,
    category: EffectCategory,
    #[serde(default)]
    tags: Vec<String>,
    render: EffectRenderSchema,
    #[serde(default)]
    editor: Vec<EditorCapability>,
    properties: Vec<PropertySchema>,
}

impl<'de> Deserialize<'de> for EffectSchema {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let declaration = EffectDeclaration::deserialize(deserializer)?;
        let property_layout =
            PropertyLayout::compile("effect", &declaration.id, declaration.properties)
                .map_err(D::Error::custom)?;
        let schema = Self {
            id: declaration.id,
            label: declaration.label,
            icon: declaration.icon,
            category: declaration.category,
            tags: declaration.tags,
            render: declaration.render,
            editor: declaration.editor,
            property_layout,
        };
        schema.validate().map_err(D::Error::custom)?;
        Ok(schema)
    }
}

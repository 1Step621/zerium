//! Plugin manifest representation and checked decoding of its API version.
use std::sync::Arc;

use serde::Deserialize;

use crate::plugin::{EffectSchema, ItemSchema, PluginError, PluginManifest};

const SUPPORTED_API_VERSION: u32 = 1;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PluginDeclaration {
    #[serde(rename = "$schema")]
    schema: Option<String>,
    api_version: u32,
    id: String,
    #[serde(default)]
    items: Vec<ItemSchema>,
    #[serde(default)]
    effects: Vec<EffectSchema>,
}

impl PluginManifest {
    pub fn from_json(source: &str) -> Result<Self, PluginError> {
        let declaration: PluginDeclaration =
            serde_json::from_str(source).map_err(|error| PluginError::InvalidManifest {
                message: format!("invalid plugin manifest: {error}"),
                source: error,
            })?;
        if declaration.api_version != SUPPORTED_API_VERSION {
            return Err(PluginError::InvalidDefinition(format!(
                "unsupported plugin API version {}; expected {SUPPORTED_API_VERSION}",
                declaration.api_version
            )));
        }
        let _schema = declaration.schema;
        let manifest = Self {
            id: declaration.id,
            items: declaration.items.into_iter().map(Arc::new).collect(),
            effects: declaration.effects.into_iter().map(Arc::new).collect(),
        };
        manifest.validate()?;
        Ok(manifest)
    }
}

//! Metadata shared by all declarations in one plugin.
use serde::{Deserialize, Deserializer, de::Error as _};

use super::{PluginManifest, validation::validate_logical_id};

const SUPPORTED_API_VERSION: u32 = 1;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PluginDeclaration {
    #[serde(rename = "$schema")]
    _schema: Option<String>,
    api_version: u32,
    id: String,
}

impl<'de> Deserialize<'de> for PluginManifest {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let declaration = PluginDeclaration::deserialize(deserializer)?;
        if declaration.api_version != SUPPORTED_API_VERSION {
            return Err(D::Error::custom(format!(
                "unsupported plugin API version {}; expected {SUPPORTED_API_VERSION}",
                declaration.api_version
            )));
        }
        validate_logical_id("plugin", &declaration.id).map_err(D::Error::custom)?;
        Ok(Self { id: declaration.id })
    }
}

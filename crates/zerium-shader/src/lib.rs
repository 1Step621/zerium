//! Shader tools shared by the application and plugin CLI, without GPU or UI dependencies.
#![deny(private_bounds, private_interfaces, unreachable_pub)]
mod error;
pub use error::ShaderError;

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use zerium_core::plugin::PluginRegistry;

mod compile;
mod generate;
mod loader;
mod validate;

pub use generate::{
    IMAGE_SAMPLER_BINDING, ImageBinding, SEQUENCE_METADATA_BINDING, SEQUENCE_TEXTURE_BINDING,
};
pub use loader::PluginLibrary;
pub use validate::{
    EffectShader, EffectShaderId, ImageAccess, ImageRead, ItemShader, ItemShaderId, RasterShader,
    ValidatedEffect, ValidatedPluginShaders, WgslModule, validate_plugins,
};
pub use zerium_core::plugin::MAX_TEXTURE_INPUTS;

/// Generate host and property interfaces from the plugin declarations.
pub fn generate(path: Option<&Path>) -> Result<PathBuf, ShaderError> {
    let root = plugin_directory(path)?;
    let modules = loader::generate_interfaces(&root)?;
    generate::install(&root, &modules)
}

/// Validate a plugin's shaders and return its editing catalog for host-specific checks.
pub fn validate(path: Option<&Path>) -> Result<Arc<PluginRegistry>, ShaderError> {
    let root = plugin_directory(path)?;
    let plugins = PluginLibrary::from_directory(&root)?;
    validate_plugins(&plugins)?;
    Ok(plugins.registry())
}

fn plugin_directory(path: Option<&Path>) -> Result<PathBuf, ShaderError> {
    let root = path
        .map(Path::to_owned)
        .map_or_else(std::env::current_dir, Ok)
        .map_err(ShaderError::WorkingDirectory)?;
    root.canonicalize().map_err(|error| ShaderError::Io {
        action: "access plugin directory",
        path: root.clone(),
        source: error,
    })
}

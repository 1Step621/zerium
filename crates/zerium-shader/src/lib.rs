//! Shader tools shared by the application and plugin CLI, without GPU or UI dependencies.
#![deny(private_bounds, private_interfaces, unreachable_pub)]
mod error;
pub use error::ShaderError;

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use generate::contract::shader_contracts;
use wesl::resolver::FileResolver;
use zerium_core::plugin::PluginRegistry;

use self::compile::source::{read_manifest, require_shader_modules};

mod compile;
mod generate;
mod validate;

pub use compile::source::{
    PluginBundle, PluginLibrary, load_embedded_plugin, load_filesystem_plugin,
};
pub use generate::{IMAGE_SAMPLER_BINDING, ImageBinding};
pub use validate::{
    EffectShader, EffectShaderId, ItemShader, ItemShaderId, RasterShader, ValidatedPluginShaders,
    WgslModule, validate_plugins,
};
pub use wesl::syntax::ModulePath;
pub use zerium_core::plugin::MAX_TEXTURE_INPUTS;

/// Generate host and property interfaces from the plugin manifest.
pub fn generate(path: Option<&Path>) -> Result<PathBuf, ShaderError> {
    let root = plugin_directory(path)?;
    let manifest = read_manifest(&root)?;
    require_shader_modules(&manifest, &FileResolver::new(&root))?;
    let contracts = shader_contracts(&manifest)?;
    let modules = generate::generated_modules(&contracts);
    generate::install(&root, &modules)
}

/// Validate a plugin's shaders and return its editing catalog for host-specific checks.
pub fn validate(path: Option<&Path>) -> Result<Arc<PluginRegistry>, ShaderError> {
    let root = plugin_directory(path)?;
    let plugins = PluginLibrary::new([load_filesystem_plugin(&root)?])?;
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

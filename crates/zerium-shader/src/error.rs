//! Shader loading, translation, and pipeline validation failures.
use std::path::PathBuf;

use thiserror::Error;
use zerium_core::plugin::PluginError;

#[derive(Debug, Error)]
pub enum ShaderError {
    #[error("cannot determine the current directory: {0}")]
    WorkingDirectory(#[source] std::io::Error),
    #[error("cannot {action} '{}': {source}", path.display())]
    Io {
        action: &'static str,
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("WESL shader '{module}' failed to translate to WGSL: {diagnostic}")]
    Compilation { module: String, diagnostic: String },
    #[error("shader '{shader}' failed to parse: {source}")]
    Parse {
        shader: String,
        #[source]
        source: Box<naga::front::wgsl::ParseError>,
    },
    #[error("shader '{shader}' failed validation: {source}")]
    Validation {
        shader: String,
        #[source]
        source: Box<naga::WithSpan<naga::valid::ValidationError>>,
    },
    #[error("compute shader '{shader}' declares invalid workgroup {size:?}")]
    Workgroup { shader: String, size: [u32; 3] },
    #[error("shader '{shader}' does not define {stage:?} entry point '{entry}'")]
    MissingEntryPoint {
        shader: String,
        stage: naga::ShaderStage,
        entry: String,
    },
    #[error("shader '{shader}' has invalid pipeline overrides for '{entry}': {diagnostic}")]
    Overrides {
        shader: String,
        entry: String,
        diagnostic: String,
    },
    #[error(transparent)]
    Plugin(#[from] PluginError),
}

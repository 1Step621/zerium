#![deny(unreachable_pub)]
mod error;
pub use error::{BoundsError, PluginError, ScriptError};

mod abi;
mod registry;
mod schema;
pub mod script;

pub use abi::{PropertyLayout, PropertyLayoutField, ShaderComponent, ShaderScalar};
pub use registry::{PluginEntries, PluginRegistry};
pub use schema::{
    PluginManifest, ShaderSchema,
    bounds::{OffsetSchema, OutputBoundsSchema, ProgramContext, program_context},
    capability::{
        AudioCapability, MAX_DECIMAL_PLACES, MAX_TEXTURE_INPUTS, PathStyle, RenderResultView,
        TextStyle, TextureInput,
    },
    editor::EditorCapability,
    effect::{
        EffectCategory, EffectRenderSchema, EffectSchema,
        passes::{ComputeDispatchDimension, EffectPassSchema},
    },
    item::{ItemCategory, ItemRenderSchema, ItemSchema, playback::ItemPlaybackSchema},
    sampling::{SampleOffsets, SampleTimeSchema},
    validation::validate_wgsl_identifier,
};
pub(crate) use schema::{
    bounds::register_functions as register_script_functions, capability::creation_frame_rates,
};

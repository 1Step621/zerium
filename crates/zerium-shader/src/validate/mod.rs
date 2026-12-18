//! Validate plugin shader modules and pipelines, producing renderer descriptions.

mod identity;
mod wgsl;

use std::{collections::BTreeMap, fmt, sync::Arc};

pub use wgsl::WgslModule;
use zerium_core::plugin::{EffectPassSchema, ShaderSchema};

pub use self::identity::{EffectShaderId, ItemShaderId};
use crate::{PluginLibrary, ShaderError, compile::compile_module};

#[derive(Clone, Debug)]
pub struct ItemShader {
    id: ItemShaderId,
    shader: RasterShader,
    vertex_count: u32,
}

impl ItemShader {
    pub fn id(&self) -> &ItemShaderId {
        &self.id
    }

    pub fn shader(&self) -> &RasterShader {
        &self.shader
    }

    pub fn vertex_count(&self) -> u32 {
        self.vertex_count
    }
}

#[derive(Clone, Debug)]
pub struct RasterShader {
    wgsl: Arc<str>,
    vertex_entry: String,
    fragment_entry: String,
    overrides: BTreeMap<String, f64>,
}

impl RasterShader {
    pub fn wgsl(&self) -> &str {
        &self.wgsl
    }

    pub fn entries(&self) -> [&str; 2] {
        [&self.vertex_entry, &self.fragment_entry]
    }

    pub fn overrides(&self) -> &BTreeMap<String, f64> {
        &self.overrides
    }
}

#[derive(Clone, Debug)]
pub enum EffectShader {
    Raster(RasterShader),
    Compute {
        wgsl: Arc<str>,
        entry: String,
        workgroup_size: [u32; 3],
        overrides: BTreeMap<String, f64>,
    },
}

#[derive(Clone, Debug)]
pub struct ValidatedPluginShaders {
    items: Vec<ItemShader>,
    effects: Vec<(EffectShaderId, EffectShader)>,
}

impl ValidatedPluginShaders {
    pub fn items(&self) -> &[ItemShader] {
        &self.items
    }

    pub fn effects(&self) -> &[(EffectShaderId, EffectShader)] {
        &self.effects
    }
}

type ValidatedModules<'a> = BTreeMap<(&'a str, &'a str), WgslModule>;

/// Translate and validate each declared module once, then check each pipeline.
/// The resulting descriptions contain no device-specific GPU objects.
pub fn validate_plugins(plugins: &PluginLibrary) -> Result<ValidatedPluginShaders, ShaderError> {
    let registry = plugins.registry();
    let mut modules = BTreeMap::new();
    for manifest in registry.manifests().values() {
        let resolver = plugins
            .resolver(manifest.id())
            .expect("registered plugins have resolvers");
        for module in manifest.shader_modules() {
            let shader = WgslModule::parse(
                format_args!("{}::{module}", manifest.id()),
                compile_module(resolver, module)?,
            )?;
            modules.insert((manifest.id(), module), shader);
        }
    }

    let mut validated = ValidatedPluginShaders {
        items: Vec::new(),
        effects: Vec::new(),
    };
    for ((plugin_id, item_id), schema) in registry.items() {
        if let Some(render) = schema.render() {
            let module = validated_module(&modules, plugin_id, render.shader().module());
            let id = ItemShaderId::plugin_item(plugin_id, item_id);
            let shader = validate_raster(module, &id, render.shader(), &BTreeMap::new())?;
            validated.items.push(ItemShader {
                id,
                shader,
                vertex_count: render.vertex_count(),
            });
        }
    }
    for ((plugin_id, effect_id), schema) in registry.effects() {
        for (pass_index, pass) in schema.render().passes().iter().enumerate() {
            let id = EffectShaderId::plugin_pass(plugin_id, effect_id, pass_index);
            let effect = match pass {
                EffectPassSchema::Sample { .. } => continue,
                EffectPassSchema::Render {
                    shader, overrides, ..
                }
                | EffectPassSchema::Temporal {
                    reducer: shader,
                    overrides,
                    ..
                } => {
                    let module = validated_module(&modules, plugin_id, shader.module());
                    EffectShader::Raster(validate_raster(module, &id, shader, overrides)?)
                }
                EffectPassSchema::Compute {
                    shader, overrides, ..
                } => {
                    let module = validated_module(&modules, plugin_id, shader.module());
                    let workgroup_size = module.validate_compute(&id, shader.entry(), overrides)?;
                    EffectShader::Compute {
                        wgsl: Arc::clone(module.source()),
                        entry: shader.entry().to_owned(),
                        workgroup_size,
                        overrides: overrides.clone(),
                    }
                }
            };
            validated.effects.push((id, effect));
        }
    }
    Ok(validated)
}

fn validated_module<'a>(
    modules: &'a ValidatedModules<'_>,
    plugin: &'a str,
    module: &'a str,
) -> &'a WgslModule {
    modules
        .get(&(plugin, module))
        .expect("declared shader modules were linked and validated")
}

fn validate_raster(
    module: &WgslModule,
    id: impl fmt::Display,
    shader: &ShaderSchema,
    overrides: &BTreeMap<String, f64>,
) -> Result<RasterShader, ShaderError> {
    module.validate_render(
        id,
        shader.vertex_entry(),
        shader.fragment_entry(),
        overrides,
    )?;
    Ok(RasterShader {
        wgsl: Arc::clone(module.source()),
        vertex_entry: shader.vertex_entry().to_owned(),
        fragment_entry: shader.fragment_entry().to_owned(),
        overrides: overrides.clone(),
    })
}

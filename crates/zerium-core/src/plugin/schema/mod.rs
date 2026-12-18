//! Plugin contracts and their semantic validation.
use std::{collections::BTreeSet, sync::Arc};

use serde::Deserialize;

use self::validation::{validate_logical_id, validate_unique_ids, validate_wgsl_identifier};
use crate::plugin::{EffectSchema, ItemSchema, PluginError};

pub(crate) mod bounds;
pub(crate) mod capability;
pub(crate) mod editor;
pub(crate) mod effect;
pub(crate) mod item;
mod persistence;
pub(crate) mod validation;

#[derive(Clone, Debug, PartialEq)]
pub struct PluginManifest {
    id: String,
    items: Vec<Arc<ItemSchema>>,
    effects: Vec<Arc<EffectSchema>>,
}

impl PluginManifest {
    fn validate(&self) -> Result<(), PluginError> {
        validate_logical_id("plugin", &self.id)?;
        if self.items.is_empty() && self.effects.is_empty() {
            return Err(PluginError::InvalidDefinition(
                "plugin must define at least one item or effect".into(),
            ));
        }

        validate_unique_ids("item", self.items.iter().map(|schema| schema.id()))?;
        validate_unique_ids("effect", self.effects.iter().map(|schema| schema.id()))?;
        Ok(())
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn items(&self) -> &[Arc<ItemSchema>] {
        &self.items
    }

    pub fn effects(&self) -> &[Arc<EffectSchema>] {
        &self.effects
    }

    pub fn shader_modules(&self) -> BTreeSet<&str> {
        let mut modules = BTreeSet::new();
        for item in self.items() {
            if let Some(render) = item.render() {
                modules.insert(render.shader().module());
            }
        }
        for effect in self.effects() {
            for pass in effect.render().passes() {
                if let Some(module) = pass.shader_module() {
                    modules.insert(module);
                }
            }
        }
        modules
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ShaderSchema {
    module: String,
    #[serde(default = "default_vertex_entry")]
    vertex_entry: String,
    #[serde(default = "default_fragment_entry")]
    fragment_entry: String,
}

impl ShaderSchema {
    pub fn module(&self) -> &str {
        &self.module
    }

    pub fn vertex_entry(&self) -> &str {
        &self.vertex_entry
    }

    pub fn fragment_entry(&self) -> &str {
        &self.fragment_entry
    }

    pub(crate) fn validate(&self, owner_kind: &str, owner_id: &str) -> Result<(), PluginError> {
        validate_shader_module(owner_kind, owner_id, &self.module)?;
        validate_wgsl_identifier("vertex entry point", &self.vertex_entry)?;
        validate_wgsl_identifier("fragment entry point", &self.fragment_entry)?;
        Ok(())
    }
}

pub(crate) fn validate_shader_module(
    owner_kind: &str,
    owner_id: &str,
    module: &str,
) -> Result<(), PluginError> {
    if module.split("::").next() == Some("generated") {
        return Err(PluginError::InvalidDefinition(format!(
            "{owner_kind} '{owner_id}' uses reserved shader module '{module}'"
        )));
    }

    for segment in module.split("::") {
        validate_wgsl_identifier("shader module path segment", segment)?;
    }
    Ok(())
}

fn default_vertex_entry() -> String {
    "vertex_main".into()
}

fn default_fragment_entry() -> String {
    "fragment_main".into()
}

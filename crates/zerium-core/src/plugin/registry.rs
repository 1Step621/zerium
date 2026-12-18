//! Deterministic lookup across structurally valid plugin manifests.
//!
//! Shader linking and validation live in the separate `zerium-shader` crate.

use std::{
    collections::{BTreeMap, btree_map::Entry},
    sync::Arc,
};

use crate::plugin::{EffectSchema, ItemSchema, PluginError, PluginManifest};

#[derive(Clone, Debug, Default)]
pub struct PluginRegistry {
    plugins: BTreeMap<String, Arc<PluginManifest>>,
    items: BTreeMap<(String, String), Arc<ItemSchema>>,
    effects: BTreeMap<(String, String), Arc<EffectSchema>>,
}

impl PluginRegistry {
    pub fn register(&mut self, plugin: PluginManifest) -> Result<(), PluginError> {
        let plugin = Arc::new(plugin);
        let plugin_id = plugin.id().to_owned();
        let entry = match self.plugins.entry(plugin_id.clone()) {
            Entry::Vacant(entry) => entry,
            Entry::Occupied(_) => {
                return Err(PluginError::InvalidDefinition(format!(
                    "duplicate plugin ID '{plugin_id}'"
                )));
            }
        };
        for schema in plugin.items() {
            self.items.insert(
                (plugin_id.clone(), schema.id().to_owned()),
                Arc::clone(schema),
            );
        }
        for schema in plugin.effects() {
            self.effects.insert(
                (plugin_id.clone(), schema.id().to_owned()),
                Arc::clone(schema),
            );
        }
        entry.insert(plugin);
        Ok(())
    }

    pub fn manifests(&self) -> &BTreeMap<String, Arc<PluginManifest>> {
        &self.plugins
    }

    pub fn items(&self) -> &BTreeMap<(String, String), Arc<ItemSchema>> {
        &self.items
    }

    pub fn effects(&self) -> &BTreeMap<(String, String), Arc<EffectSchema>> {
        &self.effects
    }

    pub fn item(&self, plugin_id: &str, item_id: &str) -> Option<Arc<ItemSchema>> {
        self.items
            .get(&(plugin_id.to_owned(), item_id.to_owned()))
            .cloned()
    }

    pub fn effect(&self, plugin_id: &str, effect_id: &str) -> Option<Arc<EffectSchema>> {
        self.effects
            .get(&(plugin_id.to_owned(), effect_id.to_owned()))
            .cloned()
    }
}

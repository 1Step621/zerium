//! Deterministic lookup of declarations by plugin ID and entry ID.

use std::{
    collections::{BTreeMap, btree_map::Entry},
    sync::Arc,
};

use crate::plugin::{EffectSchema, ItemSchema, PluginError, PluginManifest};

/// The definitions in one plugin's namespace.
#[derive(Debug)]
pub struct PluginEntries {
    items: BTreeMap<String, Arc<ItemSchema>>,
    effects: BTreeMap<String, Arc<EffectSchema>>,
}

impl PluginEntries {
    pub fn new(items: Vec<ItemSchema>, effects: Vec<EffectSchema>) -> Result<Self, PluginError> {
        if items.is_empty() && effects.is_empty() {
            return Err(PluginError::InvalidDefinition(
                "plugin must define at least one item or effect".into(),
            ));
        }
        Ok(Self {
            items: index("item", items, ItemSchema::id)?,
            effects: index("effect", effects, EffectSchema::id)?,
        })
    }

    pub fn items(&self) -> impl Iterator<Item = &ItemSchema> {
        self.items.values().map(Arc::as_ref)
    }

    pub fn effects(&self) -> impl Iterator<Item = &EffectSchema> {
        self.effects.values().map(Arc::as_ref)
    }
}

fn index<T>(
    kind: &str,
    entries: Vec<T>,
    id: impl Fn(&T) -> &str,
) -> Result<BTreeMap<String, Arc<T>>, PluginError> {
    let mut map = BTreeMap::new();
    for entry in entries {
        insert_unique(&mut map, kind, id(&entry).to_owned(), Arc::new(entry))?;
    }
    Ok(map)
}

fn insert_unique<T>(
    map: &mut BTreeMap<String, T>,
    kind: &str,
    id: String,
    value: T,
) -> Result<(), PluginError> {
    match map.entry(id) {
        Entry::Vacant(entry) => {
            entry.insert(value);
            Ok(())
        }
        Entry::Occupied(entry) => Err(PluginError::InvalidDefinition(format!(
            "duplicate {kind} ID '{}'",
            entry.key()
        ))),
    }
}

#[derive(Debug, Default)]
pub struct PluginRegistry {
    plugins: BTreeMap<String, PluginEntries>,
}

impl PluginRegistry {
    pub fn register(
        &mut self,
        manifest: PluginManifest,
        entries: PluginEntries,
    ) -> Result<(), PluginError> {
        insert_unique(&mut self.plugins, "plugin", manifest.id, entries)
    }

    pub fn plugins(&self) -> impl Iterator<Item = (&str, &PluginEntries)> {
        self.plugins
            .iter()
            .map(|(id, entries)| (id.as_str(), entries))
    }

    pub fn items(&self) -> impl Iterator<Item = (&str, &ItemSchema)> {
        self.plugins()
            .flat_map(|(id, entries)| entries.items().map(move |item| (id, item)))
    }

    pub fn effects(&self) -> impl Iterator<Item = (&str, &EffectSchema)> {
        self.plugins()
            .flat_map(|(id, entries)| entries.effects().map(move |effect| (id, effect)))
    }

    pub fn item(&self, plugin_id: &str, item_id: &str) -> Option<Arc<ItemSchema>> {
        self.plugins.get(plugin_id)?.items.get(item_id).cloned()
    }

    pub fn effect(&self, plugin_id: &str, effect_id: &str) -> Option<Arc<EffectSchema>> {
        self.plugins.get(plugin_id)?.effects.get(effect_id).cloned()
    }
}

//! Saved property defaults for creating items and effects.
use std::collections::BTreeMap;

use gpui::App;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use zerium_core::{
    project::{EffectInstanceId, PropertyOverride, SampledProperties, TimelineItem},
    property::ScalarValue,
};

use crate::app::storage::config::ConfigStore;

type Definitions = BTreeMap<String, BTreeMap<String, StoredProperties>>;

#[derive(Clone, Deserialize, Serialize)]
#[serde(transparent)]
struct StoredProperties(
    #[serde(deserialize_with = "deserialize_properties")] BTreeMap<String, Vec<Vec<ScalarValue>>>,
);

fn deserialize_properties<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<String, Vec<Vec<ScalarValue>>>, D::Error> {
    // One invalid property must not prevent the other preferences from loading.
    Ok(BTreeMap::<String, Value>::deserialize(deserializer)?
        .into_iter()
        .filter_map(|(id, value)| Some((id, serde_json::from_value(value).ok()?)))
        .collect())
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub(crate) struct CreationDefaults {
    items: Definitions,
    effects: Definitions,
}

#[derive(Clone)]
pub(crate) enum DefaultsTarget {
    Item {
        plugin_id: String,
        item_id: String,
    },
    Effect {
        plugin_id: String,
        effect_id: String,
    },
}

impl DefaultsTarget {
    pub(crate) fn for_item(item: &TimelineItem, effect: Option<EffectInstanceId>) -> Option<Self> {
        if let Some(id) = effect {
            let effect = item.effect(id)?;
            Some(Self::Effect {
                plugin_id: effect.plugin_id().to_owned(),
                effect_id: effect.schema().id().to_owned(),
            })
        } else {
            Some(Self::Item {
                plugin_id: item.plugin_id()?.to_owned(),
                item_id: item.item_id()?.to_owned(),
            })
        }
    }

    fn ids(&self) -> (&str, &str) {
        match self {
            Self::Item { plugin_id, item_id } => (plugin_id, item_id),
            Self::Effect {
                plugin_id,
                effect_id,
            } => (plugin_id, effect_id),
        }
    }
}

impl CreationDefaults {
    pub(super) fn migrate_splines(&mut self) {
        for (definitions, old, new) in [
            (&mut self.items, "spline_path", "path"),
            (&mut self.effects, "follow_spline", "follow_path"),
        ] {
            let Some(builtin) = definitions.get_mut("zerium.builtin") else {
                continue;
            };
            let Some(mut defaults) = builtin.remove(old) else {
                continue;
            };
            if builtin.contains_key(new) {
                continue;
            }
            match zerium_core::project::persistence::migrate_spline_defaults(&mut defaults.0) {
                Ok(()) => {
                    builtin.insert(new.into(), defaults);
                }
                Err(error) => log::warn!("Ignoring invalid {old} defaults: {error}"),
            }
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.items.is_empty() && self.effects.is_empty()
    }

    fn get(&self, target: &DefaultsTarget) -> Option<&StoredProperties> {
        let definitions = match target {
            DefaultsTarget::Item { .. } => &self.items,
            DefaultsTarget::Effect { .. } => &self.effects,
        };
        let (plugin, definition) = target.ids();
        definitions.get(plugin)?.get(definition)
    }

    pub(crate) fn store(&mut self, target: &DefaultsTarget, values: &SampledProperties) {
        let mut values = values.to_elements();
        for elements in values.values_mut() {
            for value in elements.iter_mut().flatten() {
                if let ScalarValue::File(Some(path)) = value
                    && let Ok(absolute) = std::path::absolute(&*path)
                {
                    *path = absolute;
                }
            }
        }
        let definitions = match target {
            DefaultsTarget::Item { .. } => &mut self.items,
            DefaultsTarget::Effect { .. } => &mut self.effects,
        };
        let (plugin, definition) = target.ids();
        definitions
            .entry(plugin.to_owned())
            .or_default()
            .insert(definition.to_owned(), StoredProperties(values));
    }
}

pub(crate) fn overrides(cx: &App, target: &DefaultsTarget) -> Vec<PropertyOverride> {
    let Ok(config) = ConfigStore::read(cx) else {
        return Vec::new();
    };
    let Some(stored) = config.creation_defaults.get(target) else {
        return Vec::new();
    };
    stored
        .0
        .iter()
        .map(|(id, elements)| PropertyOverride::from_saved_elements(id.clone(), elements.clone()))
        .collect()
}

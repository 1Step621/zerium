//! Shared persisted items, effects, properties, and animation tracks.
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

use serde::{Deserialize, Serialize};

use crate::{
    plugin::{EffectSchema, PluginRegistry},
    project::{
        BlendMode, EffectInstance, EffectInstanceId, ItemId, ItemInterval, LayerId, SceneId,
        TimelineDocument, TimelineItem, TimelineItemKind,
        persistence::{
            ProjectError,
            properties::{StoredProperties, restore_owner},
        },
    },
    property::PropertySchema,
    time::{Frame, FrameRate},
};

pub(super) fn capture_items<'a>(
    items: impl IntoIterator<Item = (LayerId, &'a TimelineItem)>,
    project_path: &Path,
) -> Vec<ProjectItem> {
    items
        .into_iter()
        .map(|(layer, item)| ProjectItem::capture(item, Some(layer), project_path))
        .collect()
}

/// A project has one ID namespace across scenes and pockets.
#[derive(Default)]
pub(super) struct ItemLoader {
    pub(super) schemas: HashMap<SceneId, Vec<PropertySchema>>,
    item_ids: HashSet<ItemId>,
    effect_ids: HashSet<EffectInstanceId>,
}

impl ItemLoader {
    pub(super) fn load_item(
        &mut self,
        item: ProjectItem,
        path: &Path,
        plugins: &PluginRegistry,
        frame_rate: FrameRate,
    ) -> Result<TimelineItem, ProjectError> {
        if item.id.get().is_nil() || !self.item_ids.insert(item.id) {
            return Err(ProjectError::InvalidData(format!(
                "Item ID {} is invalid or duplicated",
                item.id
            )));
        }
        item.into_timeline(
            path,
            &mut self.effect_ids,
            &self.schemas,
            plugins,
            frame_rate,
        )
    }

    pub(super) fn load(
        &mut self,
        items: Vec<ProjectItem>,
        path: &Path,
        plugins: &PluginRegistry,
        frame_rate: FrameRate,
    ) -> Result<Vec<(LayerId, TimelineItem)>, ProjectError> {
        let items = items
            .into_iter()
            .map(|record| {
                let layer = record.layer.ok_or_else(|| {
                    ProjectError::InvalidData("Timeline item has no layer".into())
                })?;
                let item = self.load_item(record, path, plugins, frame_rate)?;
                Ok::<_, ProjectError>((LayerId::new(layer), item))
            })
            .collect::<Result<Vec<_>, _>>()?;
        if let Some(layer) = TimelineDocument::overlapping_layer(&items) {
            return Err(ProjectError::InvalidData(format!(
                "Items overlap on layer {}",
                layer.get()
            )));
        }
        Ok(items)
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ProjectItem {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) layer: Option<u64>,
    id: ItemId,
    hidden: bool,
    start: Frame,
    duration: Frame,
    blend_mode: BlendMode,
    kind: ProjectItemKind,
    #[serde(deserialize_with = "StoredProperties::deserialize_object")]
    properties: StoredProperties,
    effects: Vec<ProjectEffect>,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum ProjectItemKind {
    Plugin { plugin_id: String, item_id: String },
    Scene { scene_id: SceneId },
}

impl ProjectItemKind {
    pub(super) fn resolve(
        self,
        plugins: &PluginRegistry,
    ) -> Result<TimelineItemKind, ProjectError> {
        Ok(match self {
            Self::Plugin { plugin_id, item_id } => {
                let schema = plugins.item(&plugin_id, &item_id).ok_or_else(|| {
                    ProjectError::InvalidData(format!(
                        "Plugin for item '{}:{}' was not found",
                        plugin_id, item_id
                    ))
                })?;
                TimelineItemKind::Plugin { plugin_id, schema }
            }
            Self::Scene { scene_id } => TimelineItemKind::Scene { scene_id },
        })
    }
}

pub(super) fn body_schemas<'a>(
    kind: &'a TimelineItemKind,
    scenes: &'a HashMap<SceneId, Vec<PropertySchema>>,
) -> Result<&'a [PropertySchema], ProjectError> {
    match kind {
        TimelineItemKind::Plugin { schema, .. } => Ok(schema.properties()),
        TimelineItemKind::Scene { scene_id } => {
            scenes.get(scene_id).map(Vec::as_slice).ok_or_else(|| {
                ProjectError::InvalidData(format!("Referenced scene {scene_id} was not found"))
            })
        }
    }
}

impl ProjectItem {
    pub(super) fn capture(
        item: &TimelineItem,
        layer: Option<LayerId>,
        project_path: &Path,
    ) -> Self {
        Self {
            layer: layer.map(|layer| layer.get()),
            id: item.id(),
            hidden: item.is_hidden(),
            start: item.start(),
            duration: item.duration(),
            blend_mode: item.blend_mode(),
            kind: match item.kind() {
                TimelineItemKind::Scene { scene_id } => ProjectItemKind::Scene {
                    scene_id: *scene_id,
                },
                TimelineItemKind::Plugin { plugin_id, schema } => ProjectItemKind::Plugin {
                    plugin_id: plugin_id.clone(),
                    item_id: schema.id().to_owned(),
                },
            },
            properties: StoredProperties::capture(item, project_path),
            effects: item.effects().iter().map(ProjectEffect::capture).collect(),
        }
    }

    fn into_timeline(
        self,
        path: &Path,
        effect_ids: &mut HashSet<EffectInstanceId>,
        scene_schemas: &HashMap<SceneId, Vec<PropertySchema>>,
        plugins: &PluginRegistry,
        frame_rate: FrameRate,
    ) -> Result<TimelineItem, ProjectError> {
        TimelineItem::validate_interval(self.start, self.duration).map_err(|error| {
            ProjectError::Edit {
                context: "Invalid item interval",
                source: error,
            }
        })?;
        let kind = self.kind.resolve(plugins)?;
        let schema = body_schemas(&kind, scene_schemas)?;
        let mut effects = Vec::with_capacity(self.effects.len());
        let mut owners = self.properties.effects;
        for effect in self.effects {
            if effect.id.get().is_nil() || !effect_ids.insert(effect.id) {
                return Err(ProjectError::InvalidData(format!(
                    "Effect ID {} is invalid or duplicated",
                    effect.id
                )));
            }
            let effect_schema = effect.resolve(plugins)?;
            let values = restore_owner(
                owners.remove(&effect.id).unwrap_or_default(),
                self.id,
                Some(effect.id),
                effect_schema.properties(),
                self.duration,
                path,
            )?;
            effects.push(EffectInstance::new(
                effect.id,
                effect.hidden,
                effect.plugin_id,
                effect_schema,
                values,
            ));
        }
        if let Some((effect, _)) = owners.first_key_value() {
            return Err(ProjectError::InvalidData(format!(
                "Unknown effect {effect} in properties for item {}",
                self.id
            )));
        }
        let properties = restore_owner(
            self.properties.item,
            self.id,
            None,
            schema,
            self.duration,
            path,
        )?;
        let interval = ItemInterval {
            item_id: self.id,
            start: self.start,
            duration: self.duration,
        };
        let item = TimelineItem::from_project(
            interval,
            self.hidden,
            self.blend_mode,
            kind,
            properties,
            effects,
            frame_rate,
        )
        .map_err(|source| ProjectError::Edit {
            context: "Invalid item playback",
            source,
        })?;
        Ok(item)
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ProjectEffect {
    id: EffectInstanceId,
    hidden: bool,
    pub(super) plugin_id: String,
    pub(super) effect_id: String,
}

impl ProjectEffect {
    fn capture(effect: &EffectInstance) -> Self {
        Self {
            id: effect.id(),
            hidden: effect.is_hidden(),
            plugin_id: effect.plugin_id().to_owned(),
            effect_id: effect.schema().id().to_owned(),
        }
    }

    pub(crate) fn id(&self) -> EffectInstanceId {
        self.id
    }

    pub(crate) fn resolve(
        &self,
        plugins: &PluginRegistry,
    ) -> Result<std::sync::Arc<EffectSchema>, ProjectError> {
        plugins
            .effect(&self.plugin_id, &self.effect_id)
            .ok_or_else(|| {
                ProjectError::InvalidData(format!(
                    "Plugin for effect '{}:{}' was not found",
                    self.plugin_id, self.effect_id
                ))
            })
    }
}

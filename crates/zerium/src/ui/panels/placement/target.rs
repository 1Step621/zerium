use gpui::App;
use rust_i18n::t;
use zerium_core::{
    plugin::TextureInput,
    project::{ItemSource, PropertyOverride, TimelineEditor, TimelineItem},
    property::{PropertySchema, ScalarPropertyType},
};

use crate::app::storage::config::defaults::{self, DefaultsTarget};

/// The selected source and string property, independent of labels and menu ordering.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct TextTarget {
    pub(super) source: ItemSource,
    property: String,
}

impl TextTarget {
    pub(super) fn first(editor: &TimelineEditor) -> Option<Self> {
        Self::available(editor)
            .into_iter()
            .next()
            .map(|(target, _)| target)
    }

    pub(super) fn matches(&self, item: &TimelineItem) -> bool {
        match &self.source {
            ItemSource::Plugin { plugin_id, item_id } => {
                item.plugin_id() == Some(plugin_id.as_str())
                    && item.item_id() == Some(item_id.as_str())
            }
            ItemSource::Scene(id) => item.scene_id() == Some(*id),
        }
    }

    pub(super) fn available(editor: &TimelineEditor) -> Vec<(Self, String)> {
        let mut plugins = editor
            .plugin_registry()
            .items()
            .iter()
            .filter(|(_, schema)| schema.render().is_some() && schema.playback().is_none())
            .collect::<Vec<_>>();
        plugins.sort_by_key(|(_, schema)| {
            !schema
                .inputs()
                .iter()
                .any(|input| matches!(input, TextureInput::Text { .. }))
        });
        let mut targets = plugins
            .into_iter()
            .flat_map(|((plugin_id, item_id), schema)| {
                Self::choices(
                    ItemSource::Plugin {
                        plugin_id: plugin_id.to_owned(),
                        item_id: item_id.to_owned(),
                    },
                    schema.label().to_owned(),
                    schema.properties().iter().collect(),
                )
            })
            .collect::<Vec<_>>();
        targets.extend(
            editor
                .scenes()
                .into_iter()
                .filter(|scene| editor.can_add_scene_instance(scene.id()))
                .flat_map(|scene| {
                    Self::choices(
                        ItemSource::Scene(scene.id()),
                        t!("text_placement.scene_target", name = scene.name()).to_string(),
                        scene.argument_schemas(),
                    )
                }),
        );
        targets
    }

    fn choices(
        source: ItemSource,
        label: String,
        schemas: Vec<&PropertySchema>,
    ) -> Vec<(Self, String)> {
        let fields = schemas
            .into_iter()
            .filter(|schema| Self::is_text(schema))
            .collect::<Vec<_>>();
        fields
            .iter()
            .map(|field| {
                let label = if fields.len() > 1 {
                    format!("{} / {}", label, field.label())
                } else {
                    label.clone()
                };
                (
                    Self {
                        source: source.clone(),
                        property: field.id().to_owned(),
                    },
                    label,
                )
            })
            .collect()
    }

    pub(super) fn property_id(&self, editor: &TimelineEditor) -> Option<&str> {
        let valid = match &self.source {
            ItemSource::Plugin { plugin_id, item_id } => {
                let item = editor.plugin_registry().item(plugin_id, item_id)?;
                item.render().is_some()
                    && item.playback().is_none()
                    && Self::is_text(item.property(&self.property)?)
            }
            ItemSource::Scene(id) => {
                editor.can_add_scene_instance(*id)
                    && Self::is_text(editor.scene(*id)?.argument(&self.property)?.input_schema())
            }
        };
        valid.then_some(&self.property)
    }

    fn is_text(schema: &PropertySchema) -> bool {
        schema
            .single_scalar()
            .is_some_and(|scalar| scalar.ty() == ScalarPropertyType::String)
    }

    pub(super) fn property_overrides(&self, cx: &App) -> Vec<PropertyOverride> {
        match &self.source {
            ItemSource::Plugin { plugin_id, item_id } => defaults::overrides(
                cx,
                &DefaultsTarget::Item {
                    plugin_id: plugin_id.clone(),
                    item_id: item_id.clone(),
                },
            ),
            ItemSource::Scene(_) => Vec::new(),
        }
    }
}

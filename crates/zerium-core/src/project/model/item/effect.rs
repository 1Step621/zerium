//! Effect instances and the item stack that owns them.

use std::sync::Arc;

use crate::{
    plugin::EffectSchema,
    project::{
        EffectInstance, PropertyOverride, SceneDefinition, TimelineEditError, TimelineItem,
        model::{EffectInstanceId, properties::PropertyValues},
    },
    time::FrameRate,
};

impl EffectInstance {
    pub(crate) fn new(
        id: EffectInstanceId,
        hidden: bool,
        plugin_id: String,
        schema: Arc<EffectSchema>,
        properties: PropertyValues,
    ) -> Self {
        Self {
            id,
            hidden,
            plugin_id,
            schema,
            properties,
        }
    }

    pub fn id(&self) -> EffectInstanceId {
        self.id
    }

    pub fn is_hidden(&self) -> bool {
        self.hidden
    }

    pub fn plugin_id(&self) -> &str {
        &self.plugin_id
    }

    pub(crate) fn properties(&self) -> &PropertyValues {
        &self.properties
    }

    pub(crate) fn reconcile_bindings(&mut self, scene: &SceneDefinition) {
        scene.reconcile_bindings(&mut self.properties, |id| self.schema.property(id));
    }

    pub fn schema(&self) -> &EffectSchema {
        &self.schema
    }
}

impl TimelineItem {
    pub(crate) fn require_visual(&self) -> Result<(), TimelineEditError> {
        if self
            .schema()
            .is_some_and(|schema| schema.render().is_none())
        {
            return Err(TimelineEditError::NonVisualItem);
        }
        Ok(())
    }

    pub(crate) fn retain_visible_effects(&mut self) {
        self.effects.retain(|effect| !effect.hidden);
    }

    pub(crate) fn append_effect_copy(&mut self, source: &EffectInstance, scene: &SceneDefinition) {
        let mut effect = source.clone();
        effect.id = EffectInstanceId::new();
        effect.reconcile_bindings(scene);
        effect.properties.visit_tracks(|track| {
            track.set_repeat(track.repeat(), self.duration);
        });
        self.effects.push(effect);
    }

    pub(crate) fn toggle_effect_visibility(&mut self, id: EffectInstanceId) -> bool {
        let Some(effect) = self.effect_mut(id) else {
            return false;
        };
        effect.hidden = !effect.hidden;
        true
    }

    pub fn effect(&self, id: EffectInstanceId) -> Option<&EffectInstance> {
        self.effects.iter().find(|effect| effect.id == id)
    }

    pub(crate) fn add_effect(
        &mut self,
        instance_id: EffectInstanceId,
        plugin_id: &str,
        schema: Arc<EffectSchema>,
        overrides: Vec<PropertyOverride>,
        frame_rate: FrameRate,
    ) -> Result<(), TimelineEditError> {
        self.require_visual()?;
        let properties = PropertyValues::for_plugin(
            schema.properties(),
            schema.inputs(),
            frame_rate,
            overrides,
        )?;
        self.effects.push(EffectInstance {
            id: instance_id,
            hidden: false,
            plugin_id: plugin_id.to_owned(),
            schema,
            properties,
        });
        Ok(())
    }

    pub(crate) fn remove_effect(&mut self, effect_id: EffectInstanceId) -> bool {
        let previous_len = self.effects.len();
        self.effects.retain(|effect| effect.id != effect_id);
        self.effects.len() != previous_len
    }

    pub(crate) fn move_effect(&mut self, effect_id: EffectInstanceId, target_index: usize) -> bool {
        let Some(source_index) = self
            .effects
            .iter()
            .position(|effect| effect.id == effect_id)
        else {
            return false;
        };
        if target_index >= self.effects.len() || source_index == target_index {
            return false;
        }
        let effect = self.effects.remove(source_index);
        self.effects.insert(target_index, effect);
        true
    }
}

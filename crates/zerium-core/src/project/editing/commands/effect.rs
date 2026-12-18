use crate::project::{
    EffectInstance, EffectInstanceId, ItemId, PropertyOverride, TimelineEditError, TimelineEditor,
};

impl TimelineEditor {
    pub fn toggle_effect_visibility(
        &mut self,
        item_id: ItemId,
        effect_id: EffectInstanceId,
    ) -> bool {
        if !self.is_item_selected(item_id) {
            return false;
        }
        let Ok(mut edit) = self.prepare_item_edit(item_id) else {
            return false;
        };
        if !edit.toggle_effect_visibility(effect_id) {
            return false;
        }
        self.commit_item_edits(None, [edit]).unwrap_or(false)
    }

    /// Append copies with fresh project-wide IDs, as a single undoable edit.
    pub fn paste_effects(
        &mut self,
        id: ItemId,
        sources: &[EffectInstance],
    ) -> Result<bool, TimelineEditError> {
        if !self.is_item_selected(id) {
            return Err(TimelineEditError::NothingSelected);
        }
        let item = self.item(id).ok_or(TimelineEditError::ItemNotFound(id))?;
        item.require_visual()?;
        if sources.is_empty() {
            return Ok(false);
        }
        let mut edit = self.prepare_item_edit(id)?;
        let scene = self.active_scene();
        for source in sources {
            if self
                .plugins
                .effect(source.plugin_id(), source.schema().id())
                .is_none()
            {
                return Err(TimelineEditError::PluginEffectNotFound {
                    plugin_id: source.plugin_id().to_owned(),
                    effect_id: source.schema().id().to_owned(),
                });
            }
            edit.append_effect_copy(source, scene);
        }
        self.commit_item_edits(None, [edit])
    }

    pub fn move_effect(
        &mut self,
        item_id: ItemId,
        effect_id: EffectInstanceId,
        offset: i32,
    ) -> bool {
        let Some(target_index) = self.effect_move_target(item_id, effect_id, offset) else {
            return false;
        };
        let Ok(mut candidate) = self.prepare_item_edit(item_id) else {
            return false;
        };
        candidate.move_effect(effect_id, target_index);
        self.commit_item_edits(None, [candidate]).unwrap_or(false)
    }

    pub fn add_item_effect(
        &mut self,
        id: ItemId,
        plugin_id: &str,
        effect_id: &str,
        overrides: Vec<PropertyOverride>,
    ) -> Result<EffectInstanceId, TimelineEditError> {
        let schema = self.plugins.effect(plugin_id, effect_id).ok_or_else(|| {
            TimelineEditError::PluginEffectNotFound {
                plugin_id: plugin_id.to_owned(),
                effect_id: effect_id.to_owned(),
            }
        })?;
        if !self.is_item_selected(id) {
            return Err(TimelineEditError::NothingSelected);
        }
        let instance_id = EffectInstanceId::new();
        let mut edit = self.prepare_item_edit(id)?;
        edit.add_effect(instance_id, plugin_id, schema, overrides, self.frame_rate())?;
        self.commit_item_edits(None, [edit])?;
        Ok(instance_id)
    }

    pub(crate) fn effect_move_target(
        &self,
        item_id: ItemId,
        effect_id: EffectInstanceId,
        offset: i32,
    ) -> Option<usize> {
        if !self.is_item_selected(item_id) {
            return None;
        }
        let effects = self.item(item_id)?.effects();
        let index = effects.iter().position(|effect| effect.id() == effect_id)?;
        let target = index.checked_add_signed(offset as isize)?;
        (target < effects.len() && target != index).then_some(target)
    }

    pub fn remove_item_effect(&mut self, item_id: ItemId, effect_id: EffectInstanceId) -> bool {
        if !self.is_item_selected(item_id) {
            return false;
        }
        let Ok(mut edit) = self.prepare_item_edit(item_id) else {
            return false;
        };
        if !edit.remove_effect(effect_id) {
            return false;
        }
        self.commit_item_edits(None, [edit]).unwrap_or(false)
    }
}

use std::{collections::HashSet, sync::Arc};

use crate::{
    media::ImportedFile,
    plugin::ItemSchema,
    project::{
        BlendMode, ItemCreation, ItemId, ItemInterval, ItemSource, LayerId, PocketId, PocketTarget,
        PropertyOverride, ResizeEdge, ResizeMode, SceneDefinition, SceneId, TimelineEditError,
        TimelineEditor, TimelineItem,
        editing::{gesture::EditSession, history::EditImpact},
        model::{
            document::{ItemBounds, ItemChange, translate_items},
            properties::PropertyValues,
        },
    },
    time::Frame,
};

/// A resize gesture owns its source intervals and invalidates after unrelated edits.
pub struct ItemResizeEdit {
    origins: Vec<TimelineItem>,
    anchor_id: ItemId,
    edge: ResizeEdge,
    mode: ResizeMode,
    session: EditSession,
}

impl ItemResizeEdit {
    pub fn is_current(&self, editor: &TimelineEditor) -> bool {
        self.session.is_current(editor)
    }

    pub fn moving_item_ids(&self) -> Vec<ItemId> {
        self.origins.iter().map(TimelineItem::id).collect()
    }
}

/// A move gesture owns its original placements and any copies until release.
pub struct ItemMoveEdit {
    origins: Vec<(LayerId, TimelineItem)>,
    bounds: ItemBounds,
    // Until the first successful insertion, snapping and previews use the originals.
    pending_sources: Option<Vec<ItemId>>,
    session: EditSession,
}

impl ItemMoveEdit {
    pub fn is_current(&self, editor: &TimelineEditor) -> bool {
        self.session.is_current(editor)
    }

    /// Start and exclusive end of each moved item for snapping.
    pub fn moving_edges(&self, frame_delta: Frame) -> Vec<Frame> {
        let mut edges = Vec::new();
        for (_, item) in &self.origins {
            edges.push(item.start().saturating_add(frame_delta));
            edges.push(item.end_exclusive().saturating_add(frame_delta));
        }
        edges
    }

    pub fn clamp_delta(&self, frame_delta: Frame, layer_delta: i64) -> (Frame, i64) {
        self.bounds.clamp_delta(frame_delta, layer_delta)
    }

    /// Items to remove from the timeline when the gesture leaves it.
    pub fn detached_item_ids(&self) -> Vec<ItemId> {
        if self.pending_sources.is_some() {
            Vec::new()
        } else {
            self.moving_item_ids()
        }
    }

    /// IDs of the moving items; before copy creation, exclude the source items from snapping.
    pub fn moving_item_ids(&self) -> Vec<ItemId> {
        self.pending_sources
            .clone()
            .unwrap_or_else(|| self.origins.iter().map(|(_, item)| item.id()).collect())
    }
}

// Item, effect, animation, and layout commands.
impl TimelineEditor {
    pub fn toggle_layer_visibility(&mut self, layer: LayerId) -> bool {
        self.edit_project_if_changed(EditImpact::Values, None, |editor| {
            editor.active_document_mut().toggle_layer_visibility(layer);
            true
        })
    }

    pub fn toggle_item_visibility(&mut self, id: ItemId) -> bool {
        if !self.is_item_selected(id) {
            return false;
        }
        let Ok(mut edit) = self.prepare_item_edit(id) else {
            return false;
        };
        edit.toggle_visibility();
        self.commit_item_edits(None, [edit]).unwrap_or(false)
    }

    pub fn set_item_blend_mode(&mut self, id: ItemId, mode: BlendMode) -> bool {
        if !self.is_item_selected(id) {
            return false;
        }
        let mut edit = self
            .prepare_item_edit(id)
            .expect("selected item must exist");
        edit.set_blend_mode(mode);
        self.commit_item_edits(None, [edit]).unwrap_or(false)
    }

    fn plugin_item_schema(
        &self,
        plugin_id: &str,
        item_id: &str,
    ) -> Result<Arc<ItemSchema>, TimelineEditError> {
        self.plugins
            .item(plugin_id, item_id)
            .ok_or_else(|| TimelineEditError::PluginItemNotFound {
                plugin_id: plugin_id.to_owned(),
                item_id: item_id.to_owned(),
            })
    }

    pub fn add_item(
        &mut self,
        layer: LayerId,
        start: Frame,
        plugin_id: &str,
        item_id: &str,
        overrides: Vec<PropertyOverride>,
    ) -> Result<ItemId, TimelineEditError> {
        let item = TimelineItem::plugin(
            plugin_id,
            self.plugin_item_schema(plugin_id, item_id)?,
            ItemCreation {
                start,
                duration: None,
                overrides,
            },
            self.frame_rate(),
        )?;
        self.insert_item(layer, item)
    }

    pub fn add_scene_instance(
        &mut self,
        layer: LayerId,
        start: Frame,
        scene_id: SceneId,
    ) -> Result<ItemId, TimelineEditError> {
        let item = Self::instantiate_scene(
            self.scene_for_instance(scene_id)?,
            ItemCreation {
                start,
                duration: None,
                overrides: Vec::new(),
            },
        )?;
        self.insert_item(layer, item)
    }

    fn insert_item(
        &mut self,
        layer: LayerId,
        item: TimelineItem,
    ) -> Result<ItemId, TimelineEditError> {
        let id = item.id();
        self.try_edit_project(EditImpact::Values, None, |editor| {
            editor.place_items(vec![(layer, item)])?;
            Ok(id)
        })
    }

    fn scene_for_instance(&self, scene_id: SceneId) -> Result<&SceneDefinition, TimelineEditError> {
        let scene = self
            .scene(scene_id)
            .ok_or(TimelineEditError::SceneNotFound(scene_id))?;
        if !self.can_add_scene_instance(scene_id) {
            return Err(TimelineEditError::RecursiveSceneReference);
        }
        Ok(scene)
    }

    fn instantiate_scene(
        scene: &SceneDefinition,
        initial: ItemCreation,
    ) -> Result<TimelineItem, TimelineEditError> {
        let duration = initial.duration.unwrap_or_else(|| scene.duration());
        let properties = PropertyValues::new(scene.argument_schemas(), initial.overrides)?;
        Ok(TimelineItem::scene_instance(
            ItemId::new(),
            initial.start,
            duration,
            scene.id(),
            properties,
        ))
    }

    /// Insert a batch at exact requested positions as one atomic, undoable edit.
    pub fn add_items(
        &mut self,
        layer: LayerId,
        source: &ItemSource,
        items: Vec<ItemCreation>,
    ) -> Result<Vec<ItemId>, TimelineEditError> {
        if items.is_empty() {
            return Ok(Vec::new());
        }

        let items = match source {
            ItemSource::Plugin { plugin_id, item_id } => {
                let schema = self.plugin_item_schema(plugin_id, item_id)?;
                items
                    .into_iter()
                    .map(|initial| {
                        TimelineItem::plugin(plugin_id, schema.clone(), initial, self.frame_rate())
                            .map(|item| (layer, item))
                    })
                    .collect::<Result<Vec<_>, _>>()?
            }
            ItemSource::Scene(id) => {
                let scene = self.scene_for_instance(*id)?;
                items
                    .into_iter()
                    .map(|initial| {
                        Self::instantiate_scene(scene, initial).map(|item| (layer, item))
                    })
                    .collect::<Result<Vec<_>, _>>()?
            }
        };
        self.commit_insertions(items)
    }

    fn item_from_file(
        &self,
        start: Frame,
        imported: &ImportedFile,
        overrides: Vec<PropertyOverride>,
    ) -> Result<TimelineItem, TimelineEditError> {
        let schema = self.plugin_item_schema(&imported.plugin_id, &imported.source_id)?;
        TimelineItem::from_file(schema, imported, start, overrides, self.frame_rate())
    }

    /// Place one import using the ordinary insertion rules.
    pub fn import_item(
        &mut self,
        layer: LayerId,
        start: Frame,
        imported: ImportedFile,
        overrides: Vec<PropertyOverride>,
    ) -> Result<ItemId, TimelineEditError> {
        let item = self.item_from_file(start, &imported, overrides)?;
        let id = self.insert_item(layer, item)?;
        self.update_media(&[imported.file], &[]);
        Ok(id)
    }

    /// Import media consecutively as one atomic, undoable edit.
    pub fn import_items(
        &mut self,
        layer: LayerId,
        start: Frame,
        imports: Vec<(ImportedFile, Vec<PropertyOverride>)>,
    ) -> Result<Vec<ItemId>, TimelineEditError> {
        if imports.is_empty() {
            return Ok(Vec::new());
        }
        let mut start = start;
        let mut items = Vec::with_capacity(imports.len());
        let mut files = Vec::with_capacity(imports.len());
        for (imported, overrides) in imports {
            let item = self.item_from_file(start, &imported, overrides)?;
            TimelineItem::validate_interval(item.start(), item.duration())?;
            start = item.end_exclusive();
            items.push((layer, item));
            files.push(imported.file);
        }
        let ids = self.commit_insertions(items)?;
        self.update_media(&files, &[]);
        Ok(ids)
    }

    /// Placement tools and Ctrl-drag require the exact destination.
    fn commit_insertions(
        &mut self,
        items: Vec<(LayerId, TimelineItem)>,
    ) -> Result<Vec<ItemId>, TimelineEditError> {
        self.try_edit_project(EditImpact::Values, None, |editor| {
            editor.apply_insertions(items)
        })
    }

    /// Ordinary insertions keep their timestamps and move down as a unit.
    pub(super) fn place_items(
        &mut self,
        mut items: Vec<(LayerId, TimelineItem)>,
    ) -> Result<Vec<ItemId>, TimelineEditError> {
        self.active_document()
            .find_free_layers(&mut items)
            .ok_or(TimelineEditError::PlacementUnavailable)?;
        self.apply_insertions(items)
    }

    /// Insert at the resolved positions inside the caller's undo transaction.
    fn apply_insertions(
        &mut self,
        items: Vec<(LayerId, TimelineItem)>,
    ) -> Result<Vec<ItemId>, TimelineEditError> {
        let ids: Vec<_> = items.iter().map(|(_, item)| item.id()).collect();
        self.apply_item_changes(
            items
                .into_iter()
                .map(|(layer, item)| ItemChange::InsertAt { item, layer }),
        )?;
        self.selection = ids.iter().copied().collect();
        Ok(ids)
    }

    /// Move items and trim their right edges together as one undoable edit.
    pub fn set_item_intervals(
        &mut self,
        intervals: Vec<ItemInterval>,
    ) -> Result<bool, TimelineEditError> {
        let mut edits = Vec::with_capacity(intervals.len());
        for interval in intervals {
            let mut candidate = self.prepare_item_edit(interval.item_id)?;
            let start = candidate.start();
            interval
                .start
                .get()
                .checked_add(interval.duration.get())
                .ok_or(TimelineEditError::PlacementUnavailable)?;
            if candidate.duration() != interval.duration {
                candidate
                    .resize_to(
                        start,
                        interval.duration,
                        ResizeMode::Trim,
                        self.frame_rate(),
                    )
                    .ok_or(TimelineEditError::PlacementUnavailable)?;
            }
            candidate.move_to(interval.start);
            edits.push(candidate);
        }
        self.commit_item_edits(None, edits)
    }

    /// Remove the requested items together as one undoable edit.
    pub fn remove_items(&mut self, ids: &[ItemId]) -> bool {
        let ids = ids
            .iter()
            .copied()
            .filter(|id| self.active_document().item(*id).is_some())
            .collect::<HashSet<_>>();
        if ids.is_empty() {
            return false;
        }
        self.edit_project_if_changed(EditImpact::Values, None, |editor| {
            let changes = ids.iter().map(|id| ItemChange::Remove(*id));
            let changed = editor.apply_item_changes(changes).unwrap_or(false);
            for id in &ids {
                editor.selection.remove(id);
            }
            changed
        })
    }

    pub fn paste_items(
        &mut self,
        sources: &[(LayerId, TimelineItem)],
        target_layer: LayerId,
        target_start: Frame,
    ) -> Option<Vec<ItemId>> {
        let mut items = sources.to_vec();
        ItemBounds::of(&items)?.position_at(&mut items, target_layer, target_start)?;
        for (_, item) in &mut items {
            item.renew_ids();
            self.prepare_transferred_item(item)?;
        }
        self.edit_project_option(EditImpact::Values, None, |editor| {
            editor.place_items(items).ok()?;
            Some(editor.selected_item_ids())
        })
    }

    /// Items from a clipboard or pocket may have been authored in a different scene.
    pub(super) fn prepare_transferred_item(&self, item: &mut TimelineItem) -> Option<()> {
        if item
            .scene_id()
            .is_some_and(|id| !self.can_add_scene_instance(id))
        {
            return None;
        }
        item.reconcile_bindings(self.active_scene(), self.project.scene_definitions());
        Some(())
    }

    fn split_candidate(&self, id: ItemId, at: Frame) -> Option<(LayerId, &TimelineItem)> {
        let item = self.item(id)?;
        if item.start() >= at || at >= item.end_exclusive() {
            return None;
        }
        Some((self.item_layer(id)?, item))
    }

    pub fn can_split_items(&self, ids: &[ItemId], at: Frame) -> bool {
        ids.iter().any(|&id| self.split_candidate(id, at).is_some())
    }

    /// Split the requested intervals using the same trim behavior as edge resizing.
    pub fn split_items(&mut self, ids: &[ItemId], at: Frame) -> bool {
        let prepare = || {
            let rate = self.frame_rate();
            let mut selected = self.selection.clone();
            let mut changes = Vec::new();
            let mut seen = HashSet::new();
            for &id in ids {
                if !seen.insert(id) {
                    continue;
                }
                let Some((layer, source)) = self.split_candidate(id, at) else {
                    continue;
                };
                let mut left = source.clone();
                let mut right = source.clone();
                left.resize_to(source.start(), at - source.start(), ResizeMode::Trim, rate)?;
                right.resize_to(at, source.end_exclusive() - at, ResizeMode::Trim, rate)?;
                right.renew_ids();
                selected.remove(&source.id());
                selected.insert(right.id());
                changes.push(ItemChange::Replace {
                    item: left,
                    layer: None,
                });
                changes.push(ItemChange::InsertAt { item: right, layer });
            }
            Some((changes, selected))
        };
        let Some((changes, selected)) = prepare() else {
            return false;
        };
        if !self.commit_item_batch(None, changes).unwrap_or(false) {
            return false;
        }
        self.selection = selected;
        true
    }

    fn capture_items(&self, ids: &[ItemId]) -> Option<Vec<TimelineItem>> {
        let mut seen = HashSet::new();
        let mut items = Vec::new();
        for &id in ids {
            if seen.insert(id) {
                items.push(self.item(id)?.clone());
            }
        }
        Some(items)
    }

    /// Capture the requested intervals as one resize operation.
    pub fn begin_item_resize(
        &self,
        ids: &[ItemId],
        anchor_id: ItemId,
        edge: ResizeEdge,
        mode: ResizeMode,
    ) -> Option<ItemResizeEdit> {
        let origins = self.capture_items(ids)?;
        if !origins.iter().any(|item| item.id() == anchor_id)
            || origins
                .iter()
                .any(|item| edge == ResizeEdge::Left && item.scene_id().is_some())
        {
            return None;
        }
        Some(ItemResizeEdit {
            origins,
            anchor_id,
            edge,
            mode,
            session: self.begin_edit_gesture(),
        })
    }

    /// Resize the captured intervals from their gesture origins.
    pub fn resize_items(&mut self, edit: &mut ItemResizeEdit, pointer: Frame) -> bool {
        let ItemResizeEdit {
            origins,
            anchor_id,
            edge,
            mode,
            session,
        } = edit;
        let anchor = origins
            .iter()
            .find(|item| item.id() == *anchor_id)
            .expect("captured resize anchor");
        let delta = pointer - edge.item_frame(anchor);
        self.update_edit_session(session, |editor| {
            let Some(edits) = editor
                .active_document()
                .prepare_resize_items_from(origins, *edge, delta, *mode)
            else {
                return false;
            };
            editor.commit_item_edits(None, edits).unwrap_or(false)
        })
    }

    pub(super) fn capture_layered_items(
        &self,
        ids: &[ItemId],
    ) -> Option<Vec<(LayerId, TimelineItem)>> {
        self.capture_items(ids)?
            .into_iter()
            .map(|item| Some((self.item_layer(item.id())?, item)))
            .collect()
    }

    /// A Ctrl-drag reserves fresh identities once, even if the first destination is blocked.
    pub fn begin_item_move(&self, ids: &[ItemId], duplicate: bool) -> Option<ItemMoveEdit> {
        let mut origins = self.capture_layered_items(ids)?;
        let bounds = ItemBounds::of(&origins)?;
        let pending_sources = duplicate.then(|| {
            origins
                .iter_mut()
                .map(|(_, item)| {
                    let id = item.id();
                    item.renew_ids();
                    id
                })
                .collect()
        });
        Some(ItemMoveEdit {
            origins,
            bounds,
            pending_sources,
            session: self.begin_edit_gesture(),
        })
    }

    /// Commit the original items into a pocket, including any live movement
    /// or temporary Ctrl-drag copies in the same undo gesture.
    pub fn pocket_items(&mut self, edit: ItemMoveEdit, target: PocketTarget) -> Option<PocketId> {
        let remove = edit.detached_item_ids();
        let ItemMoveEdit {
            origins,
            mut session,
            ..
        } = edit;
        let mut result = None;
        self.update_edit_session(&mut session, |editor| {
            result = editor.edit_project_option(EditImpact::Values, None, |editor| {
                if !remove.is_empty() {
                    editor
                        .apply_item_changes(remove.into_iter().map(ItemChange::Remove))
                        .ok()?;
                }
                editor.selection.clear();
                editor.store_items(target, origins.into_iter().map(|(_, item)| Arc::new(item)))
            });
            result.is_some()
        });
        result
    }

    pub fn move_items(
        &mut self,
        edit: &mut ItemMoveEdit,
        frame_delta: Frame,
        layer_delta: i64,
    ) -> bool {
        let (frame_delta, layer_delta) = edit.clamp_delta(frame_delta, layer_delta);
        self.update_edit_session(&mut edit.session, |editor| {
            let mut items = edit.origins.clone();
            if translate_items(&mut items, frame_delta, i128::from(layer_delta)).is_none() {
                return false;
            }
            if edit.pending_sources.is_some() {
                if editor.commit_insertions(items).is_err() {
                    return false;
                }
                edit.pending_sources = None;
                return true;
            }
            let changes = items.into_iter().map(|(layer, item)| ItemChange::Replace {
                item,
                layer: Some(layer),
            });
            let changed = editor.commit_item_batch(None, changes).unwrap_or(false);
            if changed {
                editor.selection = edit.origins.iter().map(|(_, item)| item.id()).collect();
            }
            changed
        })
    }
}

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use crate::{
    media::ImportedFile,
    plugin::ItemSchema,
    project::{
        BlendMode, ItemCreation, ItemId, ItemInterval, ItemSource, LayerId, PocketId, PocketTarget,
        PropertyOverride, ResizeEdge, ResizeMode, SceneDefinition, SceneId, TimelineEditError,
        TimelineEditor, TimelineItem,
        editing::{gesture::EditSession, history::EditImpact},
        model::{
            document::{CopyPlacement, ItemChange},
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
    copies: Option<HashMap<ItemId, ItemId>>,
    duplicate: bool,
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
        let (min_start, max_end, min_layer, max_layer) = self
            .origins
            .iter()
            .map(|(layer, item)| (item.start(), item.end_exclusive(), layer.get(), layer.get()))
            .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1), a.2.min(b.2), a.3.max(b.3)))
            .unwrap_or((Frame::ZERO, Frame::ZERO, 0, 0));
        let clamp = |delta: i64, minimum: u64, maximum: u64| {
            i128::from(delta).clamp(-i128::from(minimum), i128::from(u64::MAX - maximum)) as i64
        };
        (
            frame_delta.clamp(-min_start, Frame::MAX_POSITION - max_end),
            clamp(layer_delta, min_layer, max_layer),
        )
    }

    /// Items to remove from the timeline when the gesture leaves it.
    pub fn detached_item_ids(&self) -> Vec<ItemId> {
        if self.duplicate && self.copies.is_none() {
            Vec::new()
        } else {
            self.moving_item_ids()
        }
    }

    /// IDs of the moving items; before copy creation, exclude the source items from snapping.
    pub fn moving_item_ids(&self) -> Vec<ItemId> {
        self.origins
            .iter()
            .map(|(_, item)| {
                self.copies
                    .as_ref()
                    .map_or(item.id(), |copies| copies[&item.id()])
            })
            .collect()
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
        self.commit_item_batch(None, [ItemChange::Insert { item, layer }])?;
        self.select(id);
        Ok(id)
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
                    })
                    .collect::<Result<Vec<_>, _>>()?
            }
            ItemSource::Scene(id) => {
                let scene = self.scene_for_instance(*id)?;
                items
                    .into_iter()
                    .map(|initial| Self::instantiate_scene(scene, initial))
                    .collect::<Result<Vec<_>, _>>()?
            }
        };
        self.insert_items_at(layer, items)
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
            items.push(item);
            files.push(imported.file);
        }
        let ids = self.insert_items_at(layer, items)?;
        self.update_media(&files, &[]);
        Ok(ids)
    }

    fn insert_items_at(
        &mut self,
        layer: LayerId,
        items: Vec<TimelineItem>,
    ) -> Result<Vec<ItemId>, TimelineEditError> {
        let ids: Vec<_> = items.iter().map(|item| item.id()).collect();
        self.commit_item_batch(
            None,
            items
                .into_iter()
                .map(|item| ItemChange::InsertAt { item, layer }),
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
        self.edit_project_option(EditImpact::Values, None, |editor| {
            editor
                .insert_items(
                    sources.iter().cloned(),
                    (target_layer, target_start),
                    CopyPlacement::FindSpace,
                    true,
                )
                .map(|_| editor.selected_item_ids())
        })
    }

    pub(super) fn insert_items(
        &mut self,
        sources: impl IntoIterator<Item = (LayerId, TimelineItem)>,
        (target_layer, target_start): (LayerId, Frame),
        placement: CopyPlacement,
        duplicate: bool,
    ) -> Option<HashMap<ItemId, ItemId>> {
        let sources = sources.into_iter();
        let mut copies = Vec::with_capacity(sources.size_hint().0);
        let mut item_id_map = HashMap::new();
        let scene = self.active_scene();
        for (layer, mut item) in sources {
            if item
                .scene_id()
                .is_some_and(|id| !self.can_add_scene_instance(id))
            {
                return None;
            }
            let original_id = item.id();
            if duplicate {
                item.renew_ids();
            }
            item_id_map.insert(original_id, item.id());
            item.reconcile_bindings(scene, self.project.scene_definitions());
            copies.push((layer, item));
        }

        let planned = self.active_document().plan_item_copies(
            copies,
            target_layer,
            target_start,
            placement,
        )?;
        let changes = planned
            .into_iter()
            .map(|(layer, item)| ItemChange::InsertAt { item, layer });
        self.apply_item_changes(changes).ok()?;

        self.selection = item_id_map.values().copied().collect();
        Some(item_id_map)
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

    /// Capture one move operation, fixing duplication for its entire lifetime.
    pub fn begin_item_move(&self, ids: &[ItemId], duplicate: bool) -> Option<ItemMoveEdit> {
        let items = self.capture_items(ids)?;
        if items.is_empty() {
            return None;
        }
        let origins = items
            .into_iter()
            .map(|item| Some((self.item_layer(item.id())?, item)))
            .collect::<Option<Vec<_>>>()?;
        Some(ItemMoveEdit {
            origins,
            copies: None,
            duplicate,
            session: self.begin_edit_gesture(),
        })
    }

    /// Commit the original items into a pocket, including any live movement
    /// or temporary Ctrl-drag copies in the same undo gesture.
    pub fn pocket_items(&mut self, edit: ItemMoveEdit, target: PocketTarget) -> Option<PocketId> {
        let remove = edit.detached_item_ids();
        let ItemMoveEdit {
            origins,
            duplicate,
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
                editor.store_items(
                    target,
                    origins.into_iter().map(|(_, item)| Arc::new(item)),
                    duplicate,
                )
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
        let ItemMoveEdit {
            origins,
            copies,
            duplicate,
            session,
        } = edit;
        self.update_edit_session(session, |editor| {
            if *duplicate && copies.is_none() {
                let Some(created) =
                    editor.edit_project_option(EditImpact::Values, None, |editor| {
                        let target_layer = origins
                            .iter()
                            .map(|(layer, _)| layer.get())
                            .min()?
                            .checked_add_signed(layer_delta)?;
                        let target_start = origins
                            .iter()
                            .map(|(_, item)| item.start())
                            .min()?
                            .checked_add(frame_delta)?;
                        editor.insert_items(
                            origins.iter().cloned(),
                            (LayerId::new(target_layer), target_start),
                            CopyPlacement::Exact,
                            true,
                        )
                    })
                else {
                    return false;
                };
                *copies = Some(created);
                return true;
            }
            let positions = origins
                .iter()
                .map(|(layer, item)| {
                    let id = copies
                        .as_ref()
                        .map_or(item.id(), |copies| copies[&item.id()]);
                    (id, item.start(), *layer)
                })
                .collect::<Vec<_>>();
            let Some(edits) = editor.active_document().prepare_move_items_from(
                &positions,
                frame_delta,
                layer_delta,
            ) else {
                return false;
            };
            let changed = editor.commit_item_batch(None, edits).unwrap_or(false);
            if changed {
                editor.selection = positions.iter().map(|(id, _, _)| *id).collect();
            }
            changed
        })
    }
}

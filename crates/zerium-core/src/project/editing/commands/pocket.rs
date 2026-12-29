//! Transfers are single project edits. A failed placement leaves the item intact.
use crate::{
    project::{
        ItemId, LayerId, Pocket, PocketId, PocketTarget, TimelineEditor, TimelineItem,
        editing::history::EditImpact, model::document::CopyPlacement,
    },
    time::Frame,
};
use std::sync::Arc;

impl TimelineEditor {
    pub fn pockets(&self) -> &[Pocket] {
        &self.project.pockets
    }

    fn pocket_mut(&mut self, id: PocketId) -> Option<&mut Pocket> {
        self.project_mut()
            .pockets_mut()
            .iter_mut()
            .find(|p| p.id == id)
    }

    pub(super) fn store_items(
        &mut self,
        target: PocketTarget,
        items: impl IntoIterator<Item = Arc<TimelineItem>>,
        duplicate: bool,
    ) -> Option<PocketId> {
        let items = items.into_iter().map(|mut item| {
            if duplicate {
                Arc::make_mut(&mut item).renew_ids();
            }
            item
        });
        if let PocketTarget::Existing(id) = target {
            self.pocket_mut(id)?.items.extend(items);
            return Some(id);
        }
        let id = PocketId::new();
        self.project_mut().pockets_mut().push(Pocket {
            id,
            items: items.collect(),
        });
        Some(id)
    }

    fn take_pocket_item(
        &mut self,
        source: PocketId,
        item: ItemId,
        duplicate: bool,
    ) -> Option<Arc<TimelineItem>> {
        let pocket = self.pocket_mut(source)?;
        let index = pocket
            .items()
            .position(|candidate| candidate.id() == item)?;
        if duplicate {
            return Some(pocket.items[index].clone());
        }
        let item = pocket.items.remove(index);
        if pocket.items.is_empty() {
            self.project_mut().pockets_mut().retain(|p| p.id != source);
        }
        Some(item)
    }

    pub fn can_transfer_pocket_item(
        &self,
        source: PocketId,
        item: ItemId,
        target: PocketTarget,
        duplicate: bool,
    ) -> bool {
        let Some(pocket) = self.pockets().iter().find(|p| p.id == source) else {
            return false;
        };
        pocket.items().any(|candidate| candidate.id() == item)
            && match target {
                PocketTarget::New => duplicate || pocket.items.len() > 1,
                PocketTarget::Existing(id) => {
                    (duplicate || id != source) && self.pockets().iter().any(|p| p.id == id)
                }
            }
    }

    pub fn transfer_pocket_item(
        &mut self,
        source: PocketId,
        item: ItemId,
        target: PocketTarget,
        duplicate: bool,
    ) -> Option<PocketId> {
        if !self.can_transfer_pocket_item(source, item, target, duplicate) {
            return None;
        }
        self.edit_project_option(EditImpact::Metadata, None, |editor| {
            let item = editor.take_pocket_item(source, item, duplicate)?;
            editor.store_items(target, [item], duplicate)
        })
    }

    pub fn place_pocket_item(
        &mut self,
        source: PocketId,
        item: ItemId,
        layer: LayerId,
        start: Frame,
        duplicate: bool,
    ) -> bool {
        self.edit_project_option(EditImpact::Values, None, |editor| {
            let item = editor.take_pocket_item(source, item, duplicate)?;
            editor.insert_items(
                [(layer, Arc::unwrap_or_clone(item))],
                (layer, start),
                CopyPlacement::FindSpace,
                duplicate,
            )
        })
        .is_some()
    }

    pub fn delete_pocket(&mut self, id: PocketId) -> bool {
        self.edit_project_if_changed(EditImpact::Metadata, None, |editor| {
            let pockets = editor.project_mut().pockets_mut();
            let count = pockets.len();
            pockets.retain(|p| p.id != id);
            pockets.len() != count
        })
    }
}

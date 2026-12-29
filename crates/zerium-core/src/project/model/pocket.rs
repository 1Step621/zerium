//! A pocket holds independent items across scenes.
use std::sync::Arc;

use crate::{
    project::{PocketId, ProjectSettingsError, TimelineItem},
    time::FrameRate,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PocketTarget {
    New,
    Existing(PocketId),
}

#[derive(Clone)]
pub struct Pocket {
    pub(crate) id: PocketId,
    pub(crate) items: Vec<Arc<TimelineItem>>,
}

impl Pocket {
    pub fn id(&self) -> PocketId {
        self.id
    }

    pub fn items(&self) -> impl ExactSizeIterator<Item = &TimelineItem> {
        self.items.iter().map(Arc::as_ref)
    }

    pub(crate) fn retime(
        &mut self,
        from: FrameRate,
        to: FrameRate,
    ) -> Result<(), ProjectSettingsError> {
        for item in &mut self.items {
            *item = Arc::new(item.retimed(from, to)?);
        }
        Ok(())
    }
}

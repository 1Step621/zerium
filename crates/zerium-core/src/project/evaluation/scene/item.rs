//! Layer range and visibility for a render-result input.
use std::borrow::Borrow;

use crate::{project::LayerId, property::ScalarValue};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RenderResultSettings {
    pub start_offset: u64,
    pub end_offset: u64,
    pub hide_original: bool,
}

impl RenderResultSettings {
    pub fn read<T: Borrow<ScalarValue>>(
        start_offset: &str,
        end_offset: &str,
        hide_original: &str,
        mut value: impl FnMut(&str) -> Option<T>,
    ) -> Option<Self> {
        let start = u64::from(value(start_offset)?.borrow().as_u32()?);
        let end = u64::from(value(end_offset)?.borrow().as_u32()?);
        let hide_original = value(hide_original)?.borrow().as_bool()?;
        Some(Self {
            start_offset: start.min(end),
            end_offset: start.max(end),
            hide_original,
        })
    }

    pub fn includes(self, source: LayerId, candidate: LayerId) -> bool {
        let Some(offset) = source.get().checked_sub(candidate.get()) else {
            return false;
        };
        (self.start_offset..=self.end_offset).contains(&offset)
    }

    pub fn layer_bounds(self, source: LayerId) -> Option<(LayerId, LayerId)> {
        let top = source.get().saturating_sub(self.end_offset);
        let bottom = source.get().checked_sub(self.start_offset)?;
        Some((LayerId::new(top), LayerId::new(bottom)))
    }
}

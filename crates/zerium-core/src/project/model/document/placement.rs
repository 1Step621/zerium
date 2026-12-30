//! Collision-aware insertion, movement, and resizing of timeline intervals.

use std::collections::HashSet;

use crate::{
    project::{LayerId, TimelineDocument, TimelineItem},
    time::{Frame, FrameRate},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResizeEdge {
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ResizeMode {
    #[default]
    Trim,
    Stretch,
}

/// Extents of a nonempty set of items. The end frame is exclusive.
pub(crate) struct ItemBounds {
    pub(crate) start: Frame,
    pub(crate) end: Frame,
    pub(crate) first_layer: LayerId,
    pub(crate) last_layer: LayerId,
}

impl ItemBounds {
    pub(crate) fn of(items: &[(LayerId, TimelineItem)]) -> Option<Self> {
        let (layer, item) = items.first()?;
        let mut bounds = Self {
            start: item.start(),
            end: item.end_exclusive(),
            first_layer: *layer,
            last_layer: *layer,
        };
        for (layer, item) in &items[1..] {
            bounds.start = bounds.start.min(item.start());
            bounds.end = bounds.end.max(item.end_exclusive());
            bounds.first_layer = bounds.first_layer.min(*layer);
            bounds.last_layer = bounds.last_layer.max(*layer);
        }
        Some(bounds)
    }

    pub(crate) fn clamp_delta(&self, frames: Frame, layers: i64) -> (Frame, i64) {
        let layers = i128::from(layers).clamp(
            -i128::from(self.first_layer.get()),
            i128::from(u64::MAX - self.last_layer.get()),
        );
        (
            frames.clamp(-self.start, Frame::MAX_POSITION - self.end),
            layers as i64,
        )
    }

    pub(crate) fn position_at(
        &self,
        items: &mut [(LayerId, TimelineItem)],
        layer: LayerId,
        start: Frame,
    ) -> Option<()> {
        translate_items(
            items,
            start.checked_sub(self.start)?,
            i128::from(layer.get()) - i128::from(self.first_layer.get()),
        )
    }
}

/// Absolute placement can span the full range of unsigned layer IDs.
pub(crate) fn translate_items(
    items: &mut [(LayerId, TimelineItem)],
    frame_delta: Frame,
    layer_delta: i128,
) -> Option<()> {
    for (layer, item) in items {
        let start = item.start().checked_add(frame_delta)?;
        TimelineItem::validate_interval(start, item.duration()).ok()?;
        item.move_to(start);
        *layer = LayerId::new((i128::from(layer.get()) + layer_delta).try_into().ok()?);
    }
    Some(())
}

impl ResizeEdge {
    pub(crate) fn item_frame(self, item: &TimelineItem) -> Frame {
        match self {
            Self::Left => item.start(),
            Self::Right => item.end_exclusive(),
        }
    }

    fn delta_bounds(
        self,
        item: &TimelineItem,
        previous_end: Frame,
        next_start: Frame,
        frame_rate: FrameRate,
        mode: ResizeMode,
    ) -> (Frame, Frame) {
        let start = item.start();
        let end = item.end_exclusive();
        let (mut lower, mut upper) = match self {
            Self::Left => (previous_end - start, end - Frame::ONE - start),
            Self::Right => (start + Frame::ONE - end, next_start - end),
        };
        match mode {
            ResizeMode::Trim => {
                if self == Self::Left
                    && let Some(available) = item.left_extension(frame_rate)
                {
                    lower = lower.max(-available);
                }
            }
            ResizeMode::Stretch => {
                if let Some((minimum, maximum)) = item.stretch_duration_bounds(frame_rate) {
                    let duration = item.duration();
                    let (min_delta, max_delta) = match self {
                        Self::Left => (duration - maximum, duration - minimum),
                        Self::Right => (minimum - duration, maximum - duration),
                    };
                    lower = lower.max(min_delta);
                    upper = upper.min(max_delta);
                }
            }
        }
        (lower, upper)
    }

    fn resize_by(
        self,
        item: &mut TimelineItem,
        delta: Frame,
        frame_rate: FrameRate,
        mode: ResizeMode,
    ) -> Option<()> {
        if delta == Frame::ZERO {
            return Some(());
        }
        let start = item.start();
        let end = item.end_exclusive();
        let (new_start, new_end) = match self {
            Self::Left => (start + delta, end),
            Self::Right => (start, end + delta),
        };
        let duration = (new_end - new_start).max(Frame::ONE);
        item.resize_to(new_start, duration, mode, frame_rate)
    }
}

impl TimelineDocument {
    /// Shift the whole selection down until every requested interval fits.
    /// Only the detached items move. The document is unchanged on failure.
    pub(crate) fn find_free_layers(&self, items: &mut [(LayerId, TimelineItem)]) -> Option<()> {
        let excluded = HashSet::new();
        while items.iter().any(|(layer, item)| {
            self.overlaps_on_layer_excluding(*layer, item.start(), item.end_exclusive(), &excluded)
        }) {
            for (layer, _) in items.iter_mut() {
                *layer = LayerId::new(layer.get().checked_add(1)?);
            }
        }
        Some(())
    }

    pub(crate) fn prepare_resize_items_from(
        &self,
        origins: &[TimelineItem],
        edge: ResizeEdge,
        requested_delta: Frame,
        mode: ResizeMode,
    ) -> Option<Vec<TimelineItem>> {
        if origins.is_empty() {
            return None;
        }

        let moving = origins.iter().map(|item| item.id()).collect::<HashSet<_>>();
        if moving.len() != origins.len() || !moving.iter().all(|id| self.item(*id).is_some()) {
            return None;
        }
        let mut minimum_delta = -Frame::MAX_POSITION;
        let mut maximum_delta = Frame::MAX_POSITION;

        for origin in origins {
            let layer = self.item_layer(origin.id()).expect("validated item");
            let start = origin.start();
            let end = origin.end_exclusive();
            let mut previous_end = Frame::ZERO;
            let mut next_start = Frame::MAX_POSITION;
            for candidate in self.items_on_layer(layer) {
                if candidate.end_exclusive() <= start {
                    previous_end = previous_end.max(candidate.end_exclusive());
                }
                if candidate.start() >= end {
                    next_start = next_start.min(candidate.start());
                }
            }

            let (lower, upper) =
                edge.delta_bounds(origin, previous_end, next_start, self.frame_rate, mode);
            minimum_delta = minimum_delta.max(lower);
            maximum_delta = maximum_delta.min(upper);
        }

        if minimum_delta > maximum_delta {
            return None;
        }
        let delta = requested_delta.clamp(minimum_delta, maximum_delta);
        // Every update is relative to the captured items and values.
        origins
            .iter()
            .map(|origin| {
                let mut edit = origin.clone();
                edge.resize_by(&mut edit, delta, self.frame_rate, mode)?;
                Some(edit)
            })
            .collect()
    }
}

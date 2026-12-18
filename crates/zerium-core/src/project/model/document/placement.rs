//! Collision-aware insertion, movement, and resizing of timeline intervals.

use std::collections::HashSet;

use crate::{
    project::{ItemId, LayerId, TimelineDocument, TimelineItem, model::document::ItemChange},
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

#[derive(Clone, Copy)]
pub(crate) enum CopyPlacement {
    Exact,
    FindSpace,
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
                if let Some((minimum, maximum)) = item.stretch_duration_bounds() {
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
    /// The first free start on a layer, after the requested position.
    ///
    /// Items removed in the same batch and placements already planned in that
    /// batch do not occupy the layer.
    pub(super) fn free_start_at_or_after(
        &self,
        layer: LayerId,
        requested: Frame,
        duration: Frame,
        excluded: &HashSet<ItemId>,
        planned: &[(LayerId, TimelineItem)],
    ) -> Option<Frame> {
        let mut intervals = self
            .items_on_layer(layer)
            .filter(|item| !excluded.contains(&item.id()))
            .map(|item| (item.start(), item.end_exclusive()))
            .collect::<Vec<_>>();
        intervals.extend(
            planned
                .iter()
                .filter(|(planned_layer, _)| *planned_layer == layer)
                .map(|(_, item)| (item.start(), item.end_exclusive())),
        );
        intervals.sort_unstable();
        let mut start = requested;
        for (occupied_start, occupied_end) in intervals {
            if start + duration <= occupied_start {
                break;
            }
            start = start.max(occupied_end);
        }
        TimelineItem::validate_interval(start, duration).ok()?;
        Some(start)
    }

    /// Plan the placement of copied items so the group keeps its shape.
    ///
    /// The copies keep the identities they were given; only their placement
    /// and layer are decided here.
    pub(crate) fn plan_item_copies(
        &self,
        copies: Vec<(LayerId, TimelineItem)>,
        target_layer: LayerId,
        target_start: Frame,
        placement: CopyPlacement,
    ) -> Option<Vec<(LayerId, TimelineItem)>> {
        let minimum_layer = copies.iter().map(|(layer, _)| layer.get()).min()?;
        let minimum_start = copies.iter().map(|(_, item)| item.start()).min()?;
        let mut copies = copies
            .into_iter()
            .map(|(layer, contents)| {
                let layer_offset = layer.get().checked_sub(minimum_layer)?;
                let start_offset = contents.start().checked_sub(minimum_start)?;
                let layer = LayerId::new(target_layer.get().checked_add(layer_offset)?);
                Some((layer, start_offset, contents))
            })
            .collect::<Option<Vec<_>>>()?;
        copies.sort_unstable_by_key(|(layer, start_offset, item)| {
            (layer.get(), *start_offset, item.id().get())
        });

        let mut group_start = target_start;
        loop {
            let mut next_group_start = group_start;
            for (layer, start_offset, item) in &copies {
                let start = group_start.checked_add(*start_offset)?;
                TimelineItem::validate_interval(start, item.duration()).ok()?;
                let end = start + item.duration();
                for existing in self.items_on_layer(*layer) {
                    if start < existing.end_exclusive() && existing.start() < end {
                        let required = existing.end_exclusive().checked_sub(*start_offset)?;
                        next_group_start = next_group_start.max(required);
                    }
                }
            }
            if next_group_start == group_start {
                break;
            }
            if let CopyPlacement::Exact = placement {
                return None;
            }
            group_start = next_group_start;
        }

        Some(
            copies
                .into_iter()
                .map(|(layer, start_offset, mut item)| {
                    item.move_to(
                        group_start
                            .checked_add(start_offset)
                            .expect("copied item end was already checked"),
                    );
                    (layer, item)
                })
                .collect(),
        )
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

    pub(crate) fn prepare_move_items_from(
        &self,
        origins: &[(ItemId, Frame, LayerId)],
        frame_delta: Frame,
        layer_delta: i64,
    ) -> Option<Vec<ItemChange>> {
        if origins.is_empty() {
            return None;
        }
        let moving = origins.iter().map(|(id, _, _)| *id).collect::<HashSet<_>>();
        if moving.len() != origins.len() {
            return None;
        }
        origins
            .iter()
            .map(|(id, start, layer)| {
                let mut item = self.item(*id)?.clone();
                item.move_to(start.checked_add(frame_delta)?);
                let layer = LayerId::new(layer.get().checked_add_signed(layer_delta)?);
                Some(ItemChange::Replace {
                    item,
                    layer: Some(layer),
                })
            })
            .collect()
    }
}

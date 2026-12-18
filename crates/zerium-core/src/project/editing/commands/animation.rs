use std::{
    collections::{BTreeMap, BTreeSet},
    ops::RangeInclusive,
};

use crate::{
    project::{
        ScalarAddress, TimelineEditor,
        animation::{
            AnimationRepeat, AnimationTiming, ScalarTrack, SegmentInterpolation, StopValueSource,
        },
        editing::{gesture::EditSession, history::HistoryKey},
    },
    time::{Frame, Time},
};

impl TimelineEditor {
    pub fn can_animate_property(&self, target: &ScalarAddress) -> bool {
        self.is_item_selected(target.item_id())
            && self
                .scalar_schema(target)
                .is_some_and(|contract| contract.animatable())
            && self
                .item(target.item_id())
                .and_then(|item| item.scalar(target))
                .is_some_and(|value| value.variable_id().is_none())
    }

    pub fn set_property_animation_enabled(
        &mut self,
        target: &ScalarAddress,
        enabled: bool,
    ) -> bool {
        if !self.is_item_selected(target.item_id()) {
            return false;
        }
        let Ok(mut edit) = self.prepare_item_edit(target.item_id()) else {
            return false;
        };
        let applied = if enabled {
            self.scalar_schema(target)
                .and_then(|contract| edit.enable_animation(target, contract))
        } else {
            self.property_value_at(target, self.playhead_time())
                .and_then(|value| edit.disable_animation(target, value))
        };
        if applied.is_none() {
            return false;
        }
        self.commit_item_edits(None, [edit]).unwrap_or(false)
    }

    /// Replace timing, initializing every key with the evaluated value at the given frame.
    pub fn set_property_animation_timing(
        &mut self,
        target: &ScalarAddress,
        timing: &AnimationTiming,
        frame: Frame,
    ) -> bool {
        if !self.is_item_selected(target.item_id()) {
            return false;
        }
        let Some(contract) = self.scalar_schema(target) else {
            return false;
        };
        let Some(value) =
            self.property_value_at(target, Time::from_frame(frame, self.frame_rate()))
        else {
            return false;
        };
        let Ok(mut edit) = self.prepare_item_edit(target.item_id()) else {
            return false;
        };
        if edit
            .set_animation_timing(target, contract, timing, value)
            .is_none()
        {
            return false;
        }
        self.commit_item_edits(None, [edit]).unwrap_or(false)
    }

    /// Whether a key can be inserted at this frame within the authored pattern.
    pub fn can_insert_animation_stop(&self, address: &ScalarAddress, frame: Frame) -> bool {
        self.is_item_selected(address.item_id())
            && self.animation_track(address).is_some_and(|track| {
                frame > Frame::ZERO && frame < track.span() && track.stop_index_at(frame).is_none()
            })
    }

    /// Insert within the authored pattern, copying the requested existing stop's value.
    pub fn insert_animation_stop(
        &mut self,
        address: &ScalarAddress,
        frame: Frame,
        source: StopValueSource,
    ) -> Option<usize> {
        if !self.can_insert_animation_stop(address, frame) {
            return None;
        }
        let key = HistoryKey::AnimationStopInsertion(address.clone(), frame);
        let mut edit = self.prepare_item_edit(address.item_id()).ok()?;
        let index = edit
            .animation_track_mut(address)?
            .insert_stop(frame, source)?;
        self.commit_item_edits(Some(key), [edit])
            .ok()?
            .then_some(index)
    }

    /// Resolve an authored track in the active document.
    pub fn animation_track(&self, address: &ScalarAddress) -> Option<&ScalarTrack> {
        self.item(address.item_id())?.scalar(address)?.track()
    }
}

/// A single curve control edits one track until commit or pointer release.
pub struct AnimationTrackEdit {
    address: ScalarAddress,
    original: ScalarTrack,
    gesture: EditSession,
}

impl AnimationTrackEdit {
    pub fn is_current(&self, editor: &TimelineEditor) -> bool {
        self.gesture.is_current(editor)
    }

    pub fn initial_repeat(&self) -> AnimationRepeat {
        self.original.repeat()
    }
}

type StopSelection = BTreeMap<ScalarAddress, BTreeSet<usize>>;

fn stops_by_track(selected: &[(ScalarAddress, usize)]) -> StopSelection {
    let mut tracks = StopSelection::new();
    for (address, index) in selected {
        tracks.entry(address.clone()).or_default().insert(*index);
    }
    tracks
}

/// Selected keys move by a common offset in authored pattern frames.
pub struct AnimationStopEdit {
    targets: StopSelection,
    anchor_frame: Frame,
    range: RangeInclusive<Frame>,
    gesture: EditSession,
}

impl AnimationStopEdit {
    pub fn is_current(&self, editor: &TimelineEditor) -> bool {
        self.gesture.is_current(editor)
    }

    pub fn frame_range(&self) -> &RangeInclusive<Frame> {
        &self.range
    }
}

impl TimelineEditor {
    pub fn begin_animation_track_edit(
        &self,
        address: &ScalarAddress,
    ) -> Option<AnimationTrackEdit> {
        if !self.is_item_selected(address.item_id()) {
            return None;
        }
        Some(AnimationTrackEdit {
            address: address.clone(),
            original: self.animation_track(address)?.clone(),
            gesture: self.begin_edit_gesture(),
        })
    }

    fn edit_animation_track(
        &mut self,
        edit: &mut AnimationTrackEdit,
        update: impl FnOnce(&mut ScalarTrack, &ScalarTrack, Frame),
    ) -> bool {
        self.update_edit_session(&mut edit.gesture, |editor| {
            if !editor.is_item_selected(edit.address.item_id()) {
                return false;
            }
            let Ok(mut item) = editor.prepare_item_edit(edit.address.item_id()) else {
                return false;
            };
            let duration = item.duration();
            let Some(track) = item.animation_track_mut(&edit.address) else {
                return false;
            };
            update(track, &edit.original, duration);
            editor.commit_item_edits(None, [item]).unwrap_or(false)
        })
    }

    pub fn set_animation_interpolation(
        &mut self,
        edit: &mut AnimationTrackEdit,
        segment: usize,
        interpolation: SegmentInterpolation,
    ) -> bool {
        self.edit_animation_track(edit, |track, _, _| {
            track.set_segment_interpolation(segment, interpolation);
        })
    }

    pub fn set_animation_repeat(
        &mut self,
        edit: &mut AnimationTrackEdit,
        repeat: AnimationRepeat,
    ) -> bool {
        self.edit_animation_track(edit, |track, original, duration| {
            // An intermediate short period can merge keys. Always rescale the
            // original so dragging back restores every key and outgoing curve.
            track.clone_from(original);
            track.set_repeat(repeat, duration);
        })
    }

    /// The first selected key anchors the drag. Intersect all tracks' movement limits.
    pub fn begin_animation_stop_edit(
        &self,
        selected: &[(ScalarAddress, usize)],
    ) -> Option<AnimationStopEdit> {
        let (anchor, index) = selected.first()?;
        let track = self.animation_track(anchor)?;
        let anchor_frame = track.stops().get(*index)?.frame();
        let targets = stops_by_track(selected);
        let mut min = Frame::ZERO;
        let mut max = track.span();
        for (address, indices) in &targets {
            let offsets = self.animation_track(address)?.stop_offset_range(indices)?;
            min = min.max(anchor_frame.saturating_add(*offsets.start()));
            max = max.min(anchor_frame.saturating_add(*offsets.end()));
        }
        Some(AnimationStopEdit {
            targets,
            anchor_frame,
            range: min..=max,
            gesture: self.begin_edit_gesture(),
        })
    }

    pub fn move_animation_stop(&mut self, edit: &mut AnimationStopEdit, frame: Frame) -> bool {
        let frame = frame.clamp(*edit.range.start(), *edit.range.end());
        let offset = frame - edit.anchor_frame;
        if offset == Frame::ZERO {
            return false;
        }
        let changed = self.update_edit_session(&mut edit.gesture, |editor| {
            let mut edits = BTreeMap::new();
            for (address, indices) in &edit.targets {
                let Some(track) = editor
                    .item_edit_for(&mut edits, address.item_id())
                    .and_then(|item| item.animation_track_mut(address))
                else {
                    return false;
                };
                if !track.move_stops(indices, offset) {
                    return false;
                }
            }
            editor
                .commit_item_edits(None, edits.into_values())
                .unwrap_or(false)
        });
        if changed {
            edit.anchor_frame = frame;
        }
        changed
    }

    pub fn remove_animation_stops(&mut self, selected: &[(ScalarAddress, usize)]) -> bool {
        let mut edits = BTreeMap::new();
        let mut changed = false;
        for (address, indices) in stops_by_track(selected) {
            if !self.is_item_selected(address.item_id()) {
                return false;
            }
            let Some(track) = self
                .item_edit_for(&mut edits, address.item_id())
                .and_then(|item| item.animation_track_mut(&address))
            else {
                return false;
            };
            for index in indices.into_iter().rev() {
                changed |= track.remove_stop(index);
            }
        }
        changed
            && self
                .commit_item_edits(None, edits.into_values())
                .unwrap_or(false)
    }
}

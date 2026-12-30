use std::{collections::BTreeMap, ops::RangeInclusive};

use crate::{
    project::{
        ArrayEdit, PropertyAddress, Scalar, ScalarAddress, TimelineEditError, TimelineEditor,
        TimelineItem,
        editing::{
            gesture::{EditContext, EditSession},
            history::HistoryKey,
        },
    },
    property::{PropertyError, PropertySchema, ScalarValue},
    time::{Frame, FrameRate},
};

impl TimelineEditor {
    fn editable_schema(
        &self,
        address: &PropertyAddress,
    ) -> Result<&PropertySchema, TimelineEditError> {
        if !self.is_item_selected(address.item_id()) {
            return Err(TimelineEditError::NothingSelected);
        }
        self.property_schema(address).ok_or_else(|| {
            PropertyError::UnknownProperty {
                property_id: address.property_id().into(),
            }
            .into()
        })
    }

    pub fn edit_property(
        &mut self,
        address: &ScalarAddress,
        value: ScalarValue,
    ) -> Result<bool, TimelineEditError> {
        let schema = self.editable_schema(address.property())?;
        let mut edit = self.prepare_item_edit(address.item_id())?;
        edit.set_property_value(address, schema, value, self.frame_rate())?;
        let key = HistoryKey::Property(address.property().clone());
        self.commit_item_edits(Some(key), [edit])
    }

    /// Edit the array itself, including when it has no scalar rows.
    pub fn edit_array(
        &mut self,
        address: &PropertyAddress,
        edit: ArrayEdit,
    ) -> Result<bool, TimelineEditError> {
        let schema = self.editable_schema(address)?;
        let mut item = self.prepare_item_edit(address.item_id())?;
        item.edit_array(address, schema, edit)?;
        let changed = self.commit_item_edits(None, [item])?;
        if changed && !matches!(edit, ArrayEdit::Push) {
            self.advance_property_layout_revision();
        }
        Ok(changed)
    }
}

/// Immutable targets of a displayed key or interval endpoint. Equal neighbors
/// are resolved before editing, so crossing another value cannot recruit keys.
#[derive(Clone)]
pub struct AnimationValuePlan {
    value: ScalarValue,
    address: ScalarAddress,
    index: usize,
    targets: RangeInclusive<usize>,
    resolved_at: EditContext,
}

impl AnimationValuePlan {
    pub fn value(&self) -> &ScalarValue {
        &self.value
    }

    pub fn address(&self) -> &ScalarAddress {
        &self.address
    }

    pub fn index(&self) -> usize {
        self.index
    }
}

#[derive(Clone)]
pub enum ValueEditTarget {
    Property(ScalarAddress),
    Animation(AnimationValuePlan),
}

impl ValueEditTarget {
    pub fn address(&self) -> &ScalarAddress {
        match self {
            Self::Property(address) => address,
            Self::Animation(plan) => &plan.address,
        }
    }

    /// Compare the addressed key across drag updates, ignoring its changing value
    /// and the revision at which its edit plan was resolved.
    pub fn same_target(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Property(a), Self::Property(b)) => a == b,
            (Self::Animation(a), Self::Animation(b)) => {
                a.address == b.address && a.index == b.index
            }
            _ => false,
        }
    }

    /// Only constants and authored keys can be changed by a value edit.
    fn value<'a>(&self, editor: &'a TimelineEditor) -> Option<&'a ScalarValue> {
        match self {
            Self::Property(address) => match editor.item(address.item_id())?.scalar(address)? {
                Scalar::Constant(value) => Some(value),
                Scalar::Animated(_) | Scalar::Bound { .. } => None,
            },
            Self::Animation(plan) => Some(
                editor
                    .animation_track(&plan.address)?
                    .stops()
                    .get(plan.index)?
                    .value(),
            ),
        }
    }

    fn apply_to(
        &self,
        item: &mut TimelineItem,
        schema: &PropertySchema,
        value: ScalarValue,
        rate: FrameRate,
    ) -> Result<(), TimelineEditError> {
        match self {
            Self::Property(address) => item.set_property_value(address, schema, value, rate),
            Self::Animation(plan) => item
                .set_key_values(&plan.address, schema, plan.targets.clone(), value)
                .map_err(Into::into),
        }
    }
}

/// One value operation, shared by inspector inputs and multi-axis preview handles.
/// Plans stay fixed while successful updates advance only this operation's revision.
pub struct ValueEdit {
    targets: Vec<ValueEditTarget>,
    session: EditSession,
}

impl ValueEdit {
    /// Addresses in the order expected by `update_value_edit`.
    pub fn addresses(&self) -> impl Iterator<Item = &ScalarAddress> {
        self.targets.iter().map(ValueEditTarget::address)
    }

    /// Read the current value of a target resolved when this operation began.
    pub fn value<'a>(&self, editor: &'a TimelineEditor, index: usize) -> Option<&'a ScalarValue> {
        self.is_current(editor).then_some(())?;
        self.targets.get(index)?.value(editor)
    }

    pub fn is_current(&self, editor: &TimelineEditor) -> bool {
        self.session.is_current(editor)
    }
}

impl TimelineEditor {
    pub fn property_animation_stops(
        &self,
        address: &ScalarAddress,
        frame: Frame,
    ) -> Option<Vec<AnimationValuePlan>> {
        let item = self.item(address.item_id())?;
        let track = self.animation_track(address)?;
        let indices = track.stop_indices_for_segment(
            item.animation_clock(track, self.frame_rate())
                .local_frame_at(frame),
        );
        let segment = (indices.len() == 2).then_some(indices.start);
        indices
            .map(|index| {
                let mut plan = self.property_animation_stop(address, index)?;
                plan.targets = track.value_edit_targets(index, segment)?;
                Some(plan)
            })
            .collect()
    }

    pub fn property_animation_stop(
        &self,
        address: &ScalarAddress,
        index: usize,
    ) -> Option<AnimationValuePlan> {
        let stop = self.animation_track(address)?.stops().get(index)?;
        Some(AnimationValuePlan {
            value: stop.value().clone(),
            address: address.clone(),
            index,
            targets: index..=index,
            resolved_at: self.edit_context(),
        })
    }

    /// A typed value or step edits the currently displayed interval endpoint.
    pub fn edit_animation_stop_value(
        &mut self,
        address: &ScalarAddress,
        index: usize,
        value: ScalarValue,
    ) -> Result<bool, TimelineEditError> {
        let Some(plan) = self
            .property_animation_stops(address, self.playhead())
            .and_then(|plans| plans.into_iter().find(|plan| plan.index == index))
        else {
            return Ok(false);
        };
        let schema = self.editable_schema(address.property())?;
        let mut item = self.prepare_item_edit(address.item_id())?;
        item.set_key_values(address, schema, plan.targets, value)?;
        self.commit_item_edits(
            Some(HistoryKey::AnimationStopValue(address.clone(), index)),
            [item],
        )
    }

    /// Resolve and freeze all drag targets before the first pointer update.
    pub fn begin_value_edit(&self, targets: Vec<ValueEditTarget>) -> Option<ValueEdit> {
        let context = self.edit_context();
        if targets.is_empty() {
            return None;
        }
        for target in &targets {
            target.value(self)?;
            if !self.is_item_selected(target.address().item_id()) {
                return None;
            }
            if let ValueEditTarget::Animation(plan) = target
                && plan.resolved_at != context
            {
                return None;
            }
        }
        Some(ValueEdit {
            session: self.begin_edit_gesture(),
            targets,
        })
    }

    /// Apply every target atomically. A successful no-op leaves Undo unchanged.
    pub fn update_value_edit(
        &mut self,
        edit: &mut ValueEdit,
        values: &[ScalarValue],
    ) -> Result<bool, TimelineEditError> {
        let ValueEdit { targets, session } = edit;
        self.try_update_edit_session(session, |editor| {
            if values.len() != targets.len() {
                return Err(TimelineEditError::ValueCount {
                    expected: targets.len(),
                    actual: values.len(),
                });
            }
            let mut edits = BTreeMap::new();
            for (target, value) in targets.iter().zip(values) {
                let address = target.address();
                let schema = editor.editable_schema(address.property())?;
                let id = address.item_id();
                let item = editor
                    .item_edit_for(&mut edits, id)
                    .ok_or(TimelineEditError::ItemNotFound(id))?;
                target.apply_to(item, schema, value.clone(), editor.frame_rate())?;
            }
            editor.commit_item_edits(None, edits.into_values())
        })
    }
}

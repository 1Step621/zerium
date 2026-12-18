//! Selection and focus shared across workspace panels.
use std::cell::Cell;

use gpui::{Context, Entity, Subscription};
use zerium_core::{
    project::{
        ArrayEdit, EffectInstanceId, ItemId, PropertyAddress, ScalarAddress, TimelineEditor,
    },
    property::PropertyCoord,
};

use crate::{app::project::ProjectSession, ui::panels::SceneScope};

/// Focus is shared between panels and expires on scene or project replacement.
fn observe_selection<T: 'static>(
    editor: &Entity<TimelineEditor>,
    session: &Entity<ProjectSession>,
    cx: &mut Context<T>,
    sync: fn(&mut T, SceneScope, &TimelineEditor) -> bool,
) -> [Subscription; 2] {
    let observed_session = session.clone();
    let observed_editor = editor.clone();
    [
        cx.observe(editor, move |this, editor, cx| {
            if sync(
                this,
                SceneScope::read(&observed_session, &editor, cx),
                editor.read(cx),
            ) {
                cx.notify();
            }
        }),
        cx.observe(session, move |this, session, cx| {
            if sync(
                this,
                SceneScope::read(&session, &observed_editor, cx),
                observed_editor.read(cx),
            ) {
                cx.notify();
            }
        }),
    ]
}

/// Animation focus shared by the inspector, timeline, and curve editor.
pub(crate) struct AnimationSelection {
    address: Option<ScalarAddress>,
    property_layout_revision: u64,
    // The focused interval follows the playhead while either view is rendered,
    // so it intentionally does not trigger a second render notification.
    focused_segment: Cell<Option<usize>>,
    scope: SceneScope,
    _subscriptions: [Subscription; 2],
}

impl AnimationSelection {
    pub(in crate::ui) fn new(
        editor: &Entity<TimelineEditor>,
        session: &Entity<ProjectSession>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            address: None,
            property_layout_revision: editor.read(cx).property_layout_revision(),
            focused_segment: Cell::new(None),
            scope: SceneScope::read(session, editor, cx),
            _subscriptions: observe_selection(editor, session, cx, Self::sync),
        }
    }

    fn sync(&mut self, scope: SceneScope, editor: &TimelineEditor) -> bool {
        let scope_changed = std::mem::replace(&mut self.scope, scope) != scope;
        let revision = editor.property_layout_revision();
        let layout_changed =
            std::mem::replace(&mut self.property_layout_revision, revision) != revision;
        let Some(address) = self.address.as_ref() else {
            return false;
        };
        let moved_array = layout_changed
            && editor
                .property_schema(address.property())
                .is_some_and(|schema| schema.array_bounds().is_some());
        if scope_changed
            || moved_array
            || !editor.is_item_selected(address.item_id())
            || editor.animation_track(address).is_none()
        {
            return self.reset();
        }
        false
    }

    pub(crate) fn address(&self) -> Option<&ScalarAddress> {
        self.address.as_ref()
    }

    pub(crate) fn focused_segment(&self, editor: &TimelineEditor) -> Option<usize> {
        let address = self.address()?;
        let item = editor.item(address.item_id())?;
        let track = editor.animation_track(address)?;
        let frame = item
            .animation_clock(track, editor.frame_rate())
            .local_frame_at(editor.playhead());
        let stops = track.stops();
        let last_segment = stops.len().checked_sub(2)?;
        if let Some(segment) = self
            .focused_segment
            .get()
            .filter(|segment| *segment <= last_segment)
        {
            let start = stops[segment].frame();
            let end = stops[segment + 1].frame();
            // Shared endpoints keep the clicked or previously focused interval.
            if frame >= start && frame <= end {
                return Some(segment);
            }
        }
        let segment = stops
            .partition_point(|stop| stop.frame() < frame)
            .saturating_sub(1)
            .min(last_segment);
        self.focused_segment.set(Some(segment));
        Some(segment)
    }

    pub(crate) fn focus_segment(
        &mut self,
        address: ScalarAddress,
        segment: usize,
        editor: &Entity<TimelineEditor>,
        cx: &mut Context<Self>,
    ) {
        let current = editor.read(cx);
        if !current.is_item_selected(address.item_id())
            || current
                .animation_track(&address)
                .is_none_or(|track| track.segment_interpolation(segment).is_none())
        {
            return;
        }
        editor.update(cx, |editor, _| editor.finish_history_group());
        self.select(address, cx);
        self.focused_segment.set(Some(segment));
        cx.notify();
    }

    pub(crate) fn select(&mut self, address: ScalarAddress, cx: &mut Context<Self>) {
        if self.address.as_ref() != Some(&address) {
            self.address = Some(address);
            self.focused_segment.set(None);
            cx.notify();
        }
    }

    pub(crate) fn remap_array(
        &mut self,
        array: &PropertyAddress,
        edit: &ArrayEdit,
        layout_revision: u64,
        cx: &mut Context<Self>,
    ) {
        self.property_layout_revision = layout_revision;
        let Some(address) = &mut self.address else {
            return;
        };
        if address.property() != array {
            return;
        }
        let index = address.coord().element_index;
        match edit.remap_index(index) {
            Some(next) if next != index => {
                *address = array.at(PropertyCoord::new(next, address.coord().component_index));
                cx.notify();
            }
            None => self.clear(cx),
            _ => {}
        }
    }

    pub(crate) fn clear_if(&mut self, address: &ScalarAddress, cx: &mut Context<Self>) {
        if self.address.as_ref() == Some(address) {
            self.clear(cx);
        }
    }

    fn reset(&mut self) -> bool {
        self.focused_segment.set(None);
        self.address.take().is_some()
    }

    pub(crate) fn clear(&mut self, cx: &mut Context<Self>) {
        if self.reset() {
            cx.notify();
        }
    }
}

/// Inspector focus shared with preview handles.
pub(crate) struct InspectorSelection {
    effect: Option<(ItemId, EffectInstanceId)>,
    scope: SceneScope,
    _subscriptions: [Subscription; 2],
}

impl InspectorSelection {
    pub(in crate::ui) fn new(
        editor: &Entity<TimelineEditor>,
        session: &Entity<ProjectSession>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            effect: None,
            scope: SceneScope::read(session, editor, cx),
            _subscriptions: observe_selection(editor, session, cx, Self::sync),
        }
    }

    fn sync(&mut self, scope: SceneScope, editor: &TimelineEditor) -> bool {
        let scope_changed = std::mem::replace(&mut self.scope, scope) != scope;
        (scope_changed || self.effect(editor).is_none()) && self.effect.take().is_some()
    }

    pub(crate) fn effect(&self, editor: &TimelineEditor) -> Option<(ItemId, EffectInstanceId)> {
        let (item_id, effect_id) = self.effect?;
        if !editor.is_item_selected(item_id) {
            return None;
        }
        editor.item(item_id)?.effect(effect_id)?;
        Some((item_id, effect_id))
    }

    pub(crate) fn set_effect(
        &mut self,
        editor: &Entity<TimelineEditor>,
        effect: Option<(ItemId, EffectInstanceId)>,
        cx: &mut Context<Self>,
    ) {
        let previous = self.effect;
        let editor = editor.read(cx);
        self.effect = effect;
        // The same read rules validate both newly requested and stored focus.
        if self.effect(editor).is_none() {
            self.effect = None;
        }
        if self.effect != previous {
            cx.notify();
        }
    }
}

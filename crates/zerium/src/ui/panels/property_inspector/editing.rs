use rust_i18n::t;

use crate::ui::{components::input::color::color_input_value, panels::property_inspector::*};

impl PropertyInspector {
    pub(super) fn toggle_scene_binding(
        &self,
        variable_id: &str,
        target: &ScalarAddress,
        currently_bound: bool,
        cx: &mut Context<Self>,
    ) {
        let result = self.editor.update(cx, |editor, cx| {
            let result = if currently_bound {
                editor.disconnect_scene_variable(variable_id, target)
            } else {
                editor.connect_scene_variable(variable_id, target)
            };
            if result.is_ok() {
                cx.notify();
            }
            result
        });
        if result.is_err() {
            let message = if currently_bound {
                t!("rows.unbind_failed")
            } else {
                t!("rows.bind_failed")
            };
            self.notifications.update(cx, |notifications, cx| {
                notifications.push(message.to_string(), cx)
            });
        }
    }

    pub(crate) fn inspector_item_id(&self, cx: &App) -> Option<ItemId> {
        let editor = self.editor.read(cx);
        self.item_id
            .filter(|id| {
                editor.is_item_selected(*id)
                    && editor
                        .item(*id)
                        .is_some_and(|item| item.contains(editor.playhead()))
            })
            .or_else(|| {
                editor.selected_item_ids().into_iter().find(|id| {
                    editor
                        .item(*id)
                        .is_some_and(|item| item.contains(editor.playhead()))
                })
            })
    }

    pub(crate) fn value_at_playhead(
        &self,
        target: &ScalarAddress,
        cx: &App,
    ) -> Option<ScalarValue> {
        let editor = self.editor.read(cx);
        editor.property_value_at(
            target,
            Time::from_frame(editor.playhead(), editor.frame_rate()),
        )
    }

    /// The single domain write channel for every resolved scalar control.
    /// Parsing, clamping, and event filtering stay at the UI boundary; this
    /// method applies the validated value to the displayed item.
    pub(crate) fn set_scalar(
        &mut self,
        target: &ScalarAddress,
        value: ScalarValue,
        cx: &mut Context<Self>,
    ) -> bool {
        let item_id = target.item_id();
        if self.inspector_item_id(cx) != Some(item_id) {
            return false;
        }
        self.apply_property_edit(cx, |editor| editor.edit_property(target, value))
    }

    pub(super) fn edit_array(
        &mut self,
        address: &PropertyAddress,
        edit: ArrayEdit,
        revision: u64,
        cx: &mut Context<Self>,
    ) {
        if self.editor.read(cx).property_layout_revision() != revision {
            return;
        }
        if self.apply_property_edit(cx, |editor| editor.edit_array(address, edit))
            && !matches!(edit, ArrayEdit::Push)
        {
            let revision = self.editor.read(cx).property_layout_revision();
            self.animation_selection.update(cx, |selection, cx| {
                selection.remap_array(address, &edit, revision, cx)
            });
        }
    }

    fn apply_property_edit(
        &self,
        cx: &mut Context<Self>,
        update: impl FnOnce(&mut TimelineEditor) -> Result<bool, TimelineEditError>,
    ) -> bool {
        let result = self.editor.try_update_if_changed(cx, update);
        match result {
            Ok(changed) => changed,
            Err(error) => {
                self.notifications.update(cx, |notifications, cx| {
                    notifications.push(t!("inspector.edit_failed", error = error).to_string(), cx)
                });
                false
            }
        }
    }

    pub(super) fn animation_stop_value(&self, id: &ControlId, cx: &App) -> Option<ScalarValue> {
        let ControlId::AnimationStop { property, stop } = id else {
            return None;
        };
        (self.inspector_item_id(cx) == Some(property.item_id())).then_some(())?;
        let track = self.editor.read(cx).animation_track(property)?;
        Some(track.stops().get(*stop)?.value().clone())
    }

    pub(super) fn set_animation_stop_value(
        &mut self,
        id: &ControlId,
        value: ScalarValue,
        cx: &mut Context<Self>,
    ) -> bool {
        let ControlId::AnimationStop { property, stop } = id else {
            return false;
        };
        if self.inspector_item_id(cx) != Some(property.item_id()) {
            return false;
        }
        self.apply_property_edit(cx, |editor| {
            editor.edit_animation_stop_value(property, *stop, value)
        })
    }

    pub(super) fn apply_animation_stop_color(
        &mut self,
        id: &ControlId,
        event: &ColorPickerEvent,
        cx: &mut Context<Self>,
    ) {
        if let Some(value) = color_input_value(event).map(ScalarValue::Color) {
            self.set_animation_stop_value(id, value, cx);
        }
    }

    /// Single update channel for string text input.
    pub(crate) fn apply_string_text(
        &mut self,
        target: &ScalarAddress,
        input: &Entity<InputState>,
        event: &InputEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let InputEvent::Change = event else {
            return;
        };
        let value = input.read(cx).value().to_string();
        self.set_scalar(target, ScalarValue::String(value), cx);
    }

    /// Single update channel for color pickers.
    pub(crate) fn apply_color(
        &mut self,
        target: &ScalarAddress,
        event: &ColorPickerEvent,
        cx: &mut Context<Self>,
    ) {
        if let Some(value) = color_input_value(event).map(ScalarValue::Color) {
            self.set_scalar(target, value, cx);
        }
    }

    pub(crate) fn select_animation(&mut self, address: &ScalarAddress, cx: &mut Context<Self>) {
        if self.inspector_item_id(cx) != Some(address.item_id())
            || self.editor.read(cx).animation_track(address).is_none()
        {
            return;
        }
        self.inspector_selection.update(cx, |selection, cx| {
            selection.set_effect(
                &self.editor,
                address
                    .effect_id()
                    .map(|effect_id| (address.item_id(), effect_id)),
                cx,
            );
        });
        self.animation_selection
            .update(cx, |selection, cx| selection.select(address.clone(), cx));
    }

    pub(crate) fn set_animation_enabled(
        &mut self,
        address: &ScalarAddress,
        enabled: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.inspector_item_id(cx) != Some(address.item_id()) {
            return;
        }
        let changed = self.editor.update_if_changed(cx, |editor| {
            editor.set_property_animation_enabled(address, enabled)
        });
        if !changed {
            return;
        }
        self.animation_selection.update(cx, |selection, cx| {
            if enabled {
                selection.select(address.clone(), cx);
            } else {
                selection.clear_if(address, cx);
            }
        });
        cx.notify();
    }
}

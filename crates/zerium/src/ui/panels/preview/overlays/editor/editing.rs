use crate::{app::project::TimelineEditorEntityExt as _, ui::panels::preview::overlays::editor::*};

impl PreviewControl {
    fn edit_targets(&self, editor: &TimelineEditor) -> Option<Vec<ValueEditTarget>> {
        let mut targets = Vec::new();
        for scalar in self.scalars() {
            let address = &scalar.address;
            let Some(index) = scalar.stop else {
                targets.push(ValueEditTarget::Property(address.clone()));
                continue;
            };
            // A corner scales exactly one size key per axis. Other handles can
            // also edit equal neighboring keys on the displayed segment.
            let plan = if self.corner().is_some() {
                editor.property_animation_stop(address, index)
            } else {
                editor
                    .property_animation_stops(address, editor.playhead())?
                    .into_iter()
                    .find(|plan| plan.index() == index)
                    .or_else(|| editor.property_animation_stop(address, index))
            }?;
            targets.push(ValueEditTarget::Animation(plan));
        }
        Some(targets)
    }
}

impl Preview {
    pub(super) fn begin_editor_drag(
        &mut self,
        controls: Vec<PreviewControl>,
        pointer: Point<Pixels>,
        composition_units_per_pixel: f32,
        cx: &mut Context<Self>,
    ) {
        if !composition_units_per_pixel.is_finite() || composition_units_per_pixel <= 0. {
            return;
        }
        let editor = self.editor.read(cx);
        let mut targets = Vec::new();
        for control in &controls {
            let Some(edits) = control.edit_targets(editor) else {
                return;
            };
            targets.extend(edits);
        }
        let Some(edit) = editor.begin_value_edit(targets) else {
            return;
        };
        self.editor_drag = Some(PreviewEditorDrag {
            controls,
            pointer,
            composition_units_per_pixel,
            edit,
        });
        cx.notify();
    }

    pub(super) fn update_handle_drag(&mut self, pointer: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(origin) = &mut self.editor_drag else {
            return;
        };
        if !origin.edit.is_current(self.editor.read(cx)) {
            self.end_editor_drag(cx);
            return;
        }
        let delta = pointer - origin.pointer;
        let delta = [f32::from(delta.x), f32::from(delta.y)]
            .map(|value| value * origin.composition_units_per_pixel);
        let result = self.editor.try_update_if_changed(cx, |editor| {
            let values = origin
                .controls
                .iter()
                .flat_map(|control| control.scalars().iter().zip(control.values_at(delta)))
                .map(|(scalar, value)| {
                    let address = &scalar.address;
                    let schema = editor.scalar_schema(address)?;
                    schema.constraints().constrain(&ScalarValue::F32(value))
                })
                .collect::<Option<Vec<_>>>();
            let Some(values) = values else {
                return Ok(false);
            };
            editor.update_value_edit(&mut origin.edit, &values)
        });
        if result.is_err() {
            self.end_editor_drag(cx);
        }
    }

    pub(in crate::ui::panels::preview) fn end_editor_drag(&mut self, cx: &mut Context<Self>) {
        if let Some(drag) = self.editor_drag.take() {
            self.editor.update(cx, |editor, _| {
                if drag.edit.is_current(editor) {
                    editor.finish_history_group();
                }
            });
            cx.notify();
        }
    }
}

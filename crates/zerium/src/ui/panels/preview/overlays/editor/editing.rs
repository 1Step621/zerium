use super::*;
use crate::app::project::TimelineEditorEntityExt as _;

pub(super) enum Drag {
    Values(Rc<ValueBinding>, DragAxes),
    Path(Rc<path::PathEditor>, path::PathDrag),
}

impl Drag {
    pub(super) fn hit(&self) -> Hit {
        match self {
            Self::Values(value, axes) => Hit::Handle(HandleTarget::Value(value.clone()), *axes),
            Self::Path(path, drag) => drag.hit(path.clone()),
        }
    }
}

impl PreviewEditorDrag {
    pub(super) fn is_current(&self, editor: &TimelineEditor) -> bool {
        self.frame == editor.playhead() && self.edit.is_current(editor)
    }

    pub(super) fn matches_overlay(&self, overlay: &PreviewEditorOverlay) -> bool {
        match &self.drag {
            Drag::Values(value, _) => overlay.handles.iter().any(|handle| {
                matches!(&handle.target,HandleTarget::Value(current) if current.same_target(value))
            }),
            Drag::Path(path, _) => overlay.paths.iter().any(|current| current.target.same_target(&path.target)),
        }
    }
}

impl Preview {
    pub(super) fn begin_editor_edit(
        &mut self,
        operation: Operation,
        screen: Affine,
        event: &gpui::MouseDownEvent,
        cx: &mut Context<Self>,
    ) {
        let (drag, targets, transform, apply_on_press) = match operation {
            Operation::Values(value, axes) => {
                let targets = value.edit_targets(axes).cloned().collect();
                let transform = screen * value.placement;
                (Drag::Values(value, axes), targets, transform, false)
            }
            Operation::Path(path, command) => {
                let targets = vec![path.target.clone()];
                let transform = screen * path.placement;
                match path.begin(command) {
                    path::Edit::Click(value) => {
                        let _ = self.editor.try_update_if_changed(cx, |editor| {
                            let Some(mut edit) = editor.begin_value_edit(targets) else {
                                return Ok(false);
                            };
                            let result = editor.update_value_edit(&mut edit, &[value]);
                            editor.finish_history_group();
                            result
                        });
                        return;
                    }
                    path::Edit::Drag {
                        drag,
                        apply_on_press,
                    } => (Drag::Path(path, drag), targets, transform, apply_on_press),
                }
            }
        };
        let inverse = transform.inverse();
        if !inverse.is_finite() {
            return;
        }
        let editor = self.editor.read(cx);
        let Some(edit) = editor.begin_value_edit(targets) else {
            return;
        };
        let snap = match &drag {
            Drag::Values(value, axes) => Snap::new(editor, screen, value, *axes),
            Drag::Path(..) => None,
        };
        self.editor_drag = Some(PreviewEditorDrag {
            snap,
            drag,
            frame: editor.playhead(),
            start: inverse * vertex(event.position),
            to_screen: transform,
            edit,
        });
        if apply_on_press {
            self.update_handle_drag(event.position, event.modifiers, cx);
        }
        cx.notify();
    }

    pub(super) fn update_handle_drag(
        &mut self,
        pointer: Point<Pixels>,
        modifiers: gpui::Modifiers,
        cx: &mut Context<Self>,
    ) {
        let Some(origin) = &mut self.editor_drag else {
            return;
        };
        if !origin.is_current(self.editor.read(cx)) {
            self.end_editor_drag(cx);
            return;
        }
        let delta = origin.to_screen.inverse() * vertex(pointer) - origin.start;
        let result = self.editor.try_update_if_changed(cx, |editor| {
            let values = match &origin.drag {
                Drag::Path(_, drag) => {
                    vec![drag.value(delta, origin.to_screen, operation::independent(modifiers))]
                }
                Drag::Values(value, axes) => {
                    let snap = origin.snap.as_ref().filter(|_| !modifiers.alt);
                    let point = value.kind.moved(value.initial, delta, *axes, snap);
                    let values = origin
                        .edit
                        .addresses()
                        .map(|address| {
                            let component = [point.x, point.y][address.coord().component_index];
                            editor
                                .scalar_schema(address)?
                                .constraints()
                                .constrain(&ScalarValue::F32(component as f32))
                        })
                        .collect::<Option<Vec<_>>>();
                    let Some(values) = values else {
                        return Ok(false);
                    };
                    values
                }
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

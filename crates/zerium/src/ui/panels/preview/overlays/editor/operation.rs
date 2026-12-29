//! The same bindings drive mouse presses and the operation hint bar.
use gpui::{Modifiers, MouseDownEvent};
use rust_i18n::t;

use super::*;
use crate::ui::components::operation_hints::Hint;

pub(super) enum Operation {
    Values(Rc<ValueBinding>, DragAxes),
    Path(Rc<path::PathEditor>, path::Command),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Gesture {
    Click,
    Drag,
    DoubleClick,
    ShiftDrag,
    AltClick,
    AltDrag,
}

impl Gesture {
    fn modifiers(self) -> Modifiers {
        match self {
            Self::ShiftDrag => Modifiers::shift(),
            Self::AltClick | Self::AltDrag => Modifiers::alt(),
            _ => Modifiers::default(),
        }
    }

    fn held(self, modifiers: Modifiers) -> bool {
        self.modifiers().is_subset_of(&modifiers)
    }

    // A press starts one operation. Appending a curve and breaking a tangent
    // are continuations of that operation, decided as the pointer moves.
    fn press(hit: &Hit, event: &MouseDownEvent) -> Self {
        match hit {
            Hit::Canvas(..) | Hit::Segment { .. } => Self::Click,
            Hit::Handle(HandleTarget::Path(_, h), _) if h.is_anchor() => {
                match (
                    Self::AltClick.held(event.modifiers),
                    event.click_count,
                    Self::ShiftDrag.held(event.modifiers),
                ) {
                    (true, _, _) => Self::AltClick,
                    (_, 2, _) if h.index == 0 => Self::DoubleClick,
                    (_, _, true) => Self::ShiftDrag,
                    _ => Self::Drag,
                }
            }
            Hit::Handle(..) => Self::Drag,
        }
    }

    fn hint(self, label: &str) -> Hint {
        let input = match self {
            Self::Click | Self::AltClick => t!("hints.click"),
            Self::DoubleClick => t!("hints.double_click"),
            Self::Drag | Self::ShiftDrag | Self::AltDrag => t!("hints.drag"),
        };
        Hint::gesture(input.to_string(), t!(label).to_string(), self.modifiers())
    }
}

pub(super) fn independent(modifiers: Modifiers) -> bool {
    Gesture::AltDrag.held(modifiers)
}

fn move_label(axes: DragAxes, both: &'static str) -> &'static str {
    match axes {
        DragAxes::X => "hints.move_x",
        DragAxes::Y => "hints.move_y",
        DragAxes::Both => both,
    }
}

struct Binding {
    gesture: Gesture,
    label: &'static str,
    operation: Operation,
}

impl Hit {
    fn bindings(&self) -> Vec<Binding> {
        use Gesture::*;
        use path::Command as Path;
        let mut bindings = Vec::new();
        let mut bind = |path: &Rc<path::PathEditor>, gesture, label, command| {
            bindings.push(Binding {
                gesture,
                label,
                operation: Operation::Path(path.clone(), command),
            });
        };
        match *self {
            Hit::Handle(HandleTarget::Value(ref value), axes) => {
                let label = match value.kind {
                    ValueKind::Position { .. } => move_label(axes, "hints.move_position"),
                    ValueKind::Point => move_label(axes, "hints.move_vertex"),
                    ValueKind::Edge { .. } if axes == DragAxes::X => "hints.resize_width",
                    ValueKind::Edge { .. } => "hints.resize_height",
                    ValueKind::Corner { .. } => "hints.resize_proportionally",
                };
                let mut bind_value = |gesture, label| {
                    bindings.push(Binding {
                        gesture,
                        label,
                        operation: Operation::Values(value.clone(), axes),
                    })
                };
                bind_value(Drag, label);
                if !matches!(value.kind, ValueKind::Point) {
                    bind_value(AltDrag, "hints.no_snap");
                }
            }
            Hit::Canvas(ref path, p) if path.has_start() => {
                bind(path, Click, "hints.add_vertex", Path::Append(p));
                bind(path, Drag, "hints.add_curved_vertex", Path::Append(p));
            }
            Hit::Canvas(ref path, p) => bind(path, Click, "hints.add_vertex", Path::Start(p)),
            Hit::Segment { ref path, index, t } => {
                bind(path, Click, "hints.split_segment", Path::Split { index, t })
            }
            Hit::Handle(HandleTarget::Path(ref path, h), axes) => {
                let move_cmd = Path::Drag(path::Action::Move(h), axes);
                if h.is_anchor() {
                    bind(path, Drag, move_label(axes, "hints.move_vertex"), move_cmd);
                    if path.has_segments() {
                        bind(
                            path,
                            ShiftDrag,
                            "hints.pull_handles",
                            Path::Drag(path::Action::Tangent(h), axes),
                        );
                    }
                    bind(path, AltClick, "common.delete", Path::Delete(h.index));
                    if h.index == 0
                        && let Some(toggle) = path.toggle_command()
                    {
                        let label = if matches!(toggle, Path::Open) {
                            "hints.open_path"
                        } else {
                            "hints.close_path"
                        };
                        bind(path, DoubleClick, label, toggle);
                    }
                } else {
                    bind(
                        path,
                        Drag,
                        move_label(axes, "hints.adjust_handle"),
                        move_cmd,
                    );
                    if path.paired(h) {
                        bind(path, AltDrag, "hints.independent_curve", move_cmd);
                    }
                }
            }
        }
        bindings
    }

    pub(super) fn hints(&self) -> Vec<Hint> {
        self.bindings()
            .into_iter()
            .map(|b| b.gesture.hint(b.label))
            .collect()
    }

    pub(super) fn operation(&self, event: &MouseDownEvent) -> Option<Operation> {
        let gesture = Gesture::press(self, event);
        self.bindings()
            .into_iter()
            .find(|b| b.gesture == gesture)
            .map(|b| b.operation)
    }
}

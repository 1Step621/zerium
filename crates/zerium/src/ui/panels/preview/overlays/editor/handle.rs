use super::*;

/// The vertical arm adjusts X, the horizontal arm adjusts Y, and their
/// intersection moves both. Keep these regions identical for all point tools.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum DragAxes {
    X,
    Y,
    Both,
}

impl DragAxes {
    fn at_pointer(self, position: Point<Pixels>, pointer: Point<Pixels>) -> Option<Self> {
        let x = self.includes(0)
            && Bounds::centered_at(position, size(px(8.), px(20.))).contains(&pointer);
        let y = self.includes(1)
            && Bounds::centered_at(position, size(px(20.), px(8.))).contains(&pointer);
        match (x, y) {
            (true, true) => Some(Self::Both),
            (true, false) => Some(Self::X),
            (false, true) => Some(Self::Y),
            (false, false) => None,
        }
    }

    pub(super) fn includes(self, axis: usize) -> bool {
        matches!((self, axis), (Self::Both, _) | (Self::X, 0) | (Self::Y, 1))
    }

    fn cursor(self) -> CursorStyle {
        match self {
            Self::Both => CursorStyle::Crosshair,
            Self::X => CursorStyle::ResizeLeftRight,
            Self::Y => CursorStyle::ResizeUpDown,
        }
    }

    pub(super) fn constrain(self, delta: Vec2) -> Vec2 {
        match self {
            Self::Both => delta,
            Self::X => Vec2::new(delta.x, 0.),
            Self::Y => Vec2::new(0., delta.y),
        }
    }
}

pub(super) struct Handle {
    pub(super) position: Vertex,
    pub(super) target: HandleTarget,
}

#[derive(Clone)]
pub(super) enum HandleTarget {
    Value(Rc<ValueBinding>),
    Path(Rc<path::PathEditor>, path::Handle),
}

impl HandleTarget {
    pub(super) fn axes(&self) -> DragAxes {
        match self {
            Self::Path(..) => DragAxes::Both,
            Self::Value(v) => match &v.targets {
                [Some(_), None] => DragAxes::X,
                [None, Some(_)] => DragAxes::Y,
                _ => DragAxes::Both,
            },
        }
    }

    pub(super) fn value_kind(&self) -> Option<ValueKind> {
        match self {
            Self::Value(value) => Some(value.kind),
            Self::Path(..) => None,
        }
    }

    pub(super) fn same_target(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Path(left, a), Self::Path(right, b)) => {
                a == b && left.target.same_target(&right.target)
            }
            (Self::Value(a), Self::Value(b)) => Rc::ptr_eq(a, b) || a.same_target(b),
            _ => false,
        }
    }
}

#[derive(Clone)]
pub(super) enum Hit {
    Handle(HandleTarget, DragAxes),
    Segment {
        path: Rc<path::PathEditor>,
        index: usize,
        t: f64,
    },
    Canvas(Rc<path::PathEditor>, Vertex),
}

impl Hit {
    pub(super) fn same_target(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Handle(a, x), Self::Handle(b, y)) => x == y && a.same_target(b),
            (Self::Segment { path: a, .. }, Self::Segment { path: b, .. })
            | (Self::Canvas(a, _), Self::Canvas(b, _)) => a.target.same_target(&b.target),
            _ => false,
        }
    }

    pub(super) fn cursor(&self) -> CursorStyle {
        let Self::Handle(target, axes) = self else {
            return CursorStyle::Crosshair;
        };
        match target.value_kind() {
            Some(ValueKind::Corner { corner: [x, y], .. }) if x == y => {
                CursorStyle::ResizeUpLeftDownRight
            }
            Some(ValueKind::Corner { .. }) => CursorStyle::ResizeUpRightDownLeft,
            _ => axes.cursor(),
        }
    }
}

pub(super) struct ValueBinding {
    pub(super) kind: ValueKind,
    pub(super) placement: Affine,
    pub(super) initial: Vertex,
    pub(super) targets: [Option<ValueEditTarget>; 2],
}

impl ValueBinding {
    // The same keys may appear at both edges or all four corners. Compare
    // their role and key identities, never the moving coordinates.
    pub(super) fn same_target(&self, other: &Self) -> bool {
        let same_role = match (self.kind, other.kind) {
            (ValueKind::Position { .. }, ValueKind::Position { .. })
            | (ValueKind::Point, ValueKind::Point) => true,
            (ValueKind::Edge { end: a }, ValueKind::Edge { end: b }) => a == b,
            (ValueKind::Corner { corner: a, .. }, ValueKind::Corner { corner: b, .. }) => a == b,
            _ => false,
        };
        same_role
            && self
                .targets
                .iter()
                .zip(&other.targets)
                .all(|(a, b)| match (a, b) {
                    (Some(a), Some(b)) => a.same_target(b),
                    (None, None) => true,
                    _ => false,
                })
    }

    pub(super) fn edit_targets(&self, axes: DragAxes) -> impl Iterator<Item = &ValueEditTarget> {
        self.targets
            .iter()
            .enumerate()
            .filter(move |(axis, _)| axes.includes(*axis))
            .filter_map(|(_, target)| target.as_ref())
    }
}

#[derive(Clone, Copy)]
pub(super) enum ValueKind {
    Position {
        offsets: kurbo::Rect,
    },
    Point,
    Edge {
        end: bool,
    },
    Corner {
        corner: [bool; 2],
        direction: Vec2,
        min: f64,
        max: f64,
    },
}

impl ValueKind {
    pub(super) fn corner(
        size: Vertex,
        direction: Vec2,
        corner: [bool; 2],
        bounds: [(f64, f64); 2],
    ) -> Option<Self> {
        if size.x <= 0. || size.y <= 0. || direction == Vec2::ZERO {
            return None;
        }
        let [(xmin, xmax), (ymin, ymax)] = bounds;
        let min = (xmin / size.x).max(ymin / size.y).max(0.);
        let max = (xmax / size.x).min(ymax / size.y);
        (min <= max).then_some(Self::Corner {
            corner,
            direction,
            min,
            max,
        })
    }

    pub(super) fn moved(
        self,
        initial: Vertex,
        delta: Vec2,
        axes: DragAxes,
        snap: Option<&Snap>,
    ) -> Vertex {
        let adjust = |v| match snap {
            Some(Snap::Resize(targets)) => targets.nearest(v),
            _ => v,
        };
        match self {
            Self::Corner {
                direction,
                min,
                max,
                ..
            } => {
                // Project onto the corner's ray from the fixed origin.
                let factor = (1. + direction.dot(delta) / direction.hypot2()).clamp(min, max);
                (initial.to_vec2() * adjust(factor)).to_point()
            }
            Self::Edge { .. } => {
                let mut point = initial + delta;
                match axes {
                    DragAxes::X => point.x = adjust(point.x),
                    DragAxes::Y => point.y = adjust(point.y),
                    DragAxes::Both => unreachable!("edges edit one axis"),
                }
                point
            }
            Self::Position { .. } => {
                let point = initial + axes.constrain(delta);
                if let Some(Snap::Position([x, y])) = snap {
                    Vertex::new(x.nearest(point.x), y.nearest(point.y))
                } else {
                    point
                }
            }
            Self::Point => initial + delta,
        }
    }
}

impl PreviewEditorOverlay {
    pub(super) fn add_value(&mut self, position: Vertex, value: ValueBinding) {
        self.handles.push(Handle {
            position,
            target: HandleTarget::Value(Rc::new(value)),
        });
    }

    pub(super) fn hit(
        overlays: &[Self],
        screen: Affine,
        image: Bounds<Pixels>,
        pointer: Point<Pixels>,
    ) -> Option<Hit> {
        let mouse = vertex(pointer);
        overlays
            .iter()
            .flat_map(|overlay| &overlay.handles)
            .filter_map(|handle| {
                let center = screen * handle.position;
                let pos = pixels(center);
                let kind = handle.target.value_kind();
                let axes = if matches!(kind, Some(ValueKind::Corner { .. })) {
                    Bounds::centered_at(pos, size(px(14.), px(14.)))
                        .contains(&pointer)
                        .then_some(DragAxes::Both)?
                } else {
                    handle.target.axes().at_pointer(pos, pointer)?
                };
                // Prefer vertices over transforms only on a tie, regardless of plugin order.
                let priority = match kind {
                    None | Some(ValueKind::Point) => 0,
                    Some(ValueKind::Position { .. }) => 1,
                    Some(ValueKind::Edge { .. } | ValueKind::Corner { .. }) => 2,
                };
                Some(((center - mouse).hypot2(), priority, (&handle.target, axes)))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)))
            .map(|(_, _, (target, axes))| Hit::Handle(target.clone(), axes))
            .or_else(|| {
                if !image.contains(&pointer) {
                    return None;
                }
                overlays
                    .iter()
                    .flat_map(|overlay| overlay.paths.iter().enumerate())
                    .filter_map(|(i, path)| path.surface_hit(screen, mouse, i == 0))
                    .min_by(|a, b| a.0.total_cmp(&b.0))
                    .map(|(_, hit)| hit)
            })
    }
}

//! Geometry and edits specific to a single SVG path.
mod geometry;

use kurbo::ParamCurveNearest;

use super::*;
use zerium_core::property::path as svg;

const SEGMENT_HIT_RADIUS: f64 = 5.;

pub(super) struct PathEditor {
    pub(super) target: ValueEditTarget,
    path: BezPath,
    pub(super) placement: Affine,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Anchor,
    Incoming,
    Outgoing,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Handle {
    pub(super) index: usize,
    part: Part,
}

impl Handle {
    fn anchor(index: usize) -> Self {
        Self {
            index,
            part: Part::Anchor,
        }
    }

    pub(super) fn is_anchor(self) -> bool {
        self.part == Part::Anchor
    }
}

pub(super) enum Edit {
    Click(ScalarValue),
    Drag {
        drag: PathDrag,
        apply_on_press: bool,
    },
}

#[derive(Clone, Copy)]
pub(super) enum Command {
    Start(Vertex),
    Append(Vertex),
    Split { index: usize, t: f64 },
    Drag(Action, DragAxes),
    Delete(usize),
    Open,
    Close,
}

#[derive(Clone, Copy)]
pub(super) enum Action {
    Move(Handle),
    Tangent(Handle),
}

impl Action {
    fn handle(self) -> Handle {
        match self {
            Self::Move(handle) | Self::Tangent(handle) => handle,
        }
    }
}

pub(super) struct PathDrag {
    path: BezPath,
    action: Action,
    axes: DragAxes,
}

enum HandleMode {
    Aligned(Affine),
    Independent,
}

impl PathEditor {
    pub(super) fn new(target: ValueEditTarget, data: &str, placement: Affine) -> Option<Self> {
        Some(Self {
            target,
            path: svg::geometry(data)?,
            placement,
        })
    }

    pub(super) fn has_start(&self) -> bool {
        !self.path.elements().is_empty()
    }

    pub(super) fn has_segments(&self) -> bool {
        !self.path.is_empty()
    }

    pub(super) fn toggle_command(&self) -> Option<Command> {
        if geometry::closed(&self.path) {
            Some(Command::Open)
        } else {
            (geometry::anchors(&self.path).len() > 1).then_some(Command::Close)
        }
    }

    pub(super) fn paired(&self, handle: Handle) -> bool {
        matches!(
            geometry::adjacent(&self.path, handle.index),
            [Some(prev), Some(next)] if prev.p2 != prev.p3 && next.p1 != next.p0
        )
    }

    pub(super) fn add_to(self: &Rc<Self>, overlay: &mut PreviewEditorOverlay) {
        let anchors = geometry::anchors(&self.path);
        let mut guides = self.placement * &self.path;
        let mut add = |handle, p| {
            let position = self.placement * p;
            overlay.points.push(position);
            overlay.handles.push(super::Handle {
                position,
                target: HandleTarget::Path(self.clone(), handle),
            });
        };
        // Anchors precede coincident controls in the common hit test.
        for (i, el) in anchors.iter().enumerate() {
            add(Handle::anchor(i), el.end_point().unwrap());
        }
        for (i, segment) in self.path.segments().enumerate() {
            let c = segment.to_cubic();
            for (index, part, anchor, point) in [
                (i, Part::Outgoing, c.p0, c.p1),
                ((i + 1) % anchors.len(), Part::Incoming, c.p3, c.p2),
            ] {
                if point != anchor {
                    add(Handle { index, part }, point);
                    guides.move_to(self.placement * anchor);
                    guides.line_to(self.placement * point);
                }
            }
        }
        overlay.guides.push(guides);
    }

    pub(super) fn surface_hit(
        self: &Rc<Self>,
        scene: Affine,
        pointer: Vertex,
        primary: bool,
    ) -> Option<(f64, Hit)> {
        let screen = scene * self.placement;
        let p = screen.inverse() * pointer;
        let extent = 0. ..=svg::PATH_EXTENT;
        if !extent.contains(&p.x) || !extent.contains(&p.y) {
            return None;
        }
        let nearest = self
            .path
            .segments()
            .enumerate()
            .map(|(i, segment)| (i + 1, (screen * segment).nearest(pointer, 0.1)))
            .filter(|(_, n)| n.distance_sq <= SEGMENT_HIT_RADIUS.powi(2))
            .min_by(|(_, a), (_, b)| a.distance_sq.total_cmp(&b.distance_sq));
        if let Some((index, n)) = nearest {
            return Some((
                n.distance_sq,
                Hit::Segment {
                    path: self.clone(),
                    index,
                    t: n.t,
                },
            ));
        }
        (primary && !geometry::closed(&self.path))
            .then(|| (f64::INFINITY, Hit::Canvas(self.clone(), p)))
    }

    pub(super) fn begin(&self, operation: Command) -> Edit {
        let mut path = self.path.clone();
        let drag = |path, action, axes, apply_on_press| Edit::Drag {
            drag: PathDrag { path, action, axes },
            apply_on_press,
        };
        match operation {
            Command::Start(p) => path.move_to(p),
            Command::Delete(index) => geometry::remove(&mut path, index),
            Command::Open => geometry::open(&mut path),
            Command::Close => path.close_path(),
            Command::Drag(action, axes) => return drag(path, action, axes, false),
            Command::Append(p) => {
                path.line_to(p);
                let anchor = Handle::anchor(path.elements().len() - 1);
                return drag(path, Action::Tangent(anchor), DragAxes::Both, true);
            }
            Command::Split { index, t } => {
                geometry::split(&mut path, index, t);
                return drag(
                    path,
                    Action::Move(Handle::anchor(index)),
                    DragAxes::Both,
                    true,
                );
            }
        }
        Edit::Click(ScalarValue::Path(path.to_svg()))
    }
}

impl PathDrag {
    pub(super) fn hit(&self, path: Rc<PathEditor>) -> Hit {
        Hit::Handle(HandleTarget::Path(path, self.action.handle()), self.axes)
    }

    pub(super) fn value(&self, delta: Vec2, screen: Affine, independent: bool) -> ScalarValue {
        let delta = self.axes.constrain(delta);
        if delta == Vec2::ZERO {
            return ScalarValue::Path(self.path.to_svg());
        }
        let mode = if independent {
            HandleMode::Independent
        } else {
            HandleMode::Aligned(screen)
        };
        let mut path = self.path.clone();
        geometry::drag(&mut path, self.action, delta, mode);
        ScalarValue::Path(path.to_svg())
    }
}

//! Editing a single SVG subpath. Anchor indices are BezPath element indices.
use kurbo::{BezPath, CubicBez, ParamCurve, PathEl, Point, Vec2};

use super::{Action, HandleMode, Part};

pub(super) use zerium_core::property::path::{anchors, closed};

/// Segment i ends at vertex i. The closing segment, when present, ends at vertex 0.
pub(super) fn adjacent(path: &BezPath, i: usize) -> [Option<CubicBez>; 2] {
    let before = if i == 0 { anchors(path).len() } else { i };
    [before, i + 1].map(|index| path.get_seg(index).map(|s| s.to_cubic()))
}

pub(super) fn open(path: &mut BezPath) {
    let count = anchors(path).len();
    path.pop();
    // Keep the only curve of a single-vertex loop when reopening.
    if count > 1 {
        path.truncate(count);
    }
}

pub(super) fn split(path: &mut BezPath, index: usize, t: f64) {
    let segment = path.get_seg(index).expect("hit segment");
    let mut elements = std::mem::take(path).into_elements();
    if elements[index] != PathEl::ClosePath {
        elements[index] = segment.subsegment(t..1.).as_path_el();
    }
    elements.insert(index, segment.subsegment(0. ..t).as_path_el());
    *path = BezPath::from_vec(elements);
}

fn set_edge(path: &mut BezPath, index: usize, count: usize, c: CubicBez) {
    let straight = c.p0 == c.p1 && c.p2 == c.p3;
    let curve = PathEl::CurveTo(c.p1, c.p2, c.p3);
    if index == count {
        // Z supplies a straight closing segment. Only curves need an explicit command.
        path.truncate(index);
        if !straight {
            path.push(curve);
        }
        path.close_path();
    } else {
        path.elements_mut()[index] = if straight {
            PathEl::LineTo(c.p3)
        } else {
            curve
        };
    }
}

pub(super) fn remove(path: &mut BezPath, i: usize) {
    let points = anchors(path);
    if points.len() <= 2 {
        let remaining = points.get(1 - i).and_then(PathEl::end_point);
        path.truncate(0);
        if let Some(p) = remaining {
            path.move_to(p);
        }
        return;
    }
    if let [Some(prev), Some(next)] = adjacent(path, i) {
        let index = if i == 0 { points.len() } else { i + 1 };
        set_edge(
            path,
            index,
            points.len(),
            CubicBez::new(prev.p0, prev.p1, next.p2, next.p3),
        );
    }
    let mut elements = std::mem::take(path).into_elements();
    elements.remove(i);
    if i == 0 {
        elements[0] = PathEl::MoveTo(elements[0].end_point().unwrap());
    }
    *path = BezPath::from_vec(elements);
}

impl HandleMode {
    fn opposite(self, anchor: Point, moved: Point, other: Point) -> Point {
        let Self::Aligned(screen) = self else {
            return other;
        };
        // Preserve the opposite handle's displayed length even under non-uniform scaling.
        let center = screen * anchor;
        let length = (screen * moved - center).hypot();
        if length == 0. || other == anchor {
            return other;
        }
        let ratio = (screen * other - center).hypot() / length;
        anchor - (moved - anchor) * ratio
    }
}

pub(super) fn drag(path: &mut BezPath, action: Action, delta: Vec2, mode: HandleMode) {
    let handle = action.handle();
    let i = handle.index;
    let [prev, next] = adjacent(path, i);
    let p = path.elements()[i].end_point().unwrap();
    let a = prev.map_or(p, |c| c.p2);
    let b = next.map_or(p, |c| c.p1);
    let (p, a, b) = match (action, handle.part) {
        (Action::Tangent(_), _) if next.is_none() => (p, p + delta, b),
        (Action::Tangent(_), _) => (p, p - delta, p + delta),
        (_, Part::Anchor) => (p + delta, a + delta, b + delta),
        (_, Part::Incoming) => (p, a + delta, mode.opposite(p, a + delta, b)),
        (_, Part::Outgoing) => (p, mode.opposite(p, b + delta, a), b + delta),
    };
    let count = anchors(path).len();
    if i == 0 {
        path.elements_mut()[0] = PathEl::MoveTo(p);
    }
    if count == 1 && prev.is_some() {
        set_edge(path, 1, count, CubicBez::new(p, b, a, p));
        return;
    }
    if let Some(c) = prev
        && (c.p2 != a || c.p3 != p)
    {
        let index = if i == 0 { count } else { i };
        set_edge(path, index, count, CubicBez::new(c.p0, c.p1, a, p));
    }
    if let Some(c) = next
        && (c.p0 != p || c.p1 != b)
    {
        set_edge(path, i + 1, count, CubicBez::new(p, b, c.p2, c.p3));
    }
}

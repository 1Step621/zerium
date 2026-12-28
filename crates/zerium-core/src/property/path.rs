//! Single SVG subpaths shared by animation, preview editing, and rasterization.
use std::cell::OnceCell;

use kurbo::{Affine, BezPath, ParamCurve, ParamCurveArclen, PathEl, PathSeg, Point};
use svgtypes::{SimplePathSegment as Segment, SimplifyingPathParser};

use super::MAX_PATH_BYTES;

pub(super) fn valid(data: &str) -> bool {
    use svgtypes::{PathParser, PathSegment};

    if data.len() > MAX_PATH_BYTES {
        return false;
    }
    // SVG starts a new subpath on a second move or any drawing command after Z.
    let mut commands = PathParser::from(data).enumerate();
    while let Some((index, command)) = commands.next() {
        match command {
            Err(_) => return false,
            Ok(PathSegment::MoveTo { .. }) if index != 0 => return false,
            Ok(PathSegment::ClosePath { .. }) => return commands.next().is_none(),
            _ => {}
        }
    }
    true
}

/// Both the preview and the path texture use a 100 by 100 coordinate space.
pub const PATH_EXTENT: f64 = 100.;

/// Resolve relative commands, shorthand, and arcs the same way for editing and rendering.
/// kurbo's SVG lexer can drop implicit coordinates with an explicit plus sign.
pub fn geometry(data: &str) -> Option<BezPath> {
    let mut path = BezPath::new();
    for segment in SimplifyingPathParser::from(data) {
        match segment.ok()? {
            Segment::MoveTo { x, y } => path.move_to((x, y)),
            Segment::LineTo { x, y } => path.line_to((x, y)),
            Segment::Quadratic { x1, y1, x, y } => path.quad_to((x1, y1), (x, y)),
            Segment::CurveTo {
                x1,
                y1,
                x2,
                y2,
                x,
                y,
            } => path.curve_to((x1, y1), (x2, y2), (x, y)),
            Segment::ClosePath => path.close_path(),
        }
    }
    path.is_finite().then_some(path)
}

pub fn closed(path: &BezPath) -> bool {
    path.elements().last() == Some(&PathEl::ClosePath)
}

/// A curve returning to the start before Z shares its endpoint with MoveTo.
pub fn anchors(path: &BezPath) -> &[PathEl] {
    let Some(open) = path.elements().strip_suffix(&[PathEl::ClosePath]) else {
        return path.elements();
    };
    match open {
        [first, .., last] if first.end_point() == last.end_point() => &open[..open.len() - 1],
        _ => open,
    }
}

/// Pair anchors in drawing order. The track returns the authored value at
/// the next key, so incompatible shapes hold even when easing reaches 1 early.
pub(crate) fn interpolate(from: &str, to: &str, progress: f32) -> Option<String> {
    if progress == 0. || from == to {
        return Some(from.to_owned());
    }
    let a = geometry(from)?;
    let b = geometry(to)?;
    if closed(&a) != closed(&b) || anchors(&a).len() != anchors(&b).len() {
        return None;
    }
    if progress == 1. {
        return Some(to.to_owned());
    }
    let t = f64::from(progress);
    let start = |path: &BezPath| path.elements().first()?.end_point();
    let mut result = BezPath::new();
    result.move_to(start(&a)?.lerp(start(&b)?, t));

    // segments() includes the implicit straight closing edge of Z. A curve
    // ending at the first anchor already supplies that edge.
    let mut segments = b.segments();
    for left in a.segments() {
        let right = segments.next()?;
        if let (PathSeg::Line(l), PathSeg::Line(r)) = (left, right) {
            result.line_to(l.p1.lerp(r.p1, t));
        } else {
            let l = left.to_cubic();
            let r = right.to_cubic();
            result.curve_to(l.p1.lerp(r.p1, t), l.p2.lerp(r.p2, t), l.p3.lerp(r.p3, t));
        }
    }
    if segments.next().is_some() || !result.is_finite() {
        return None;
    }
    if closed(&a) {
        result.close_path();
    }
    // Expanded shorthand and intermediate coordinates can exceed the size
    // limit even when both keys fit. Keep the preceding key in that case.
    let data = result.to_svg();
    (data.len() <= MAX_PATH_BYTES).then_some(data)
}

/// Measure in the caller's coordinate space. Trimming uses normalized path
/// coordinates, while motion follows distance in the scaled composition.
pub struct MeasuredPath {
    path: BezPath,
    lengths: OnceCell<(Vec<f64>, f64)>,
}

const ACCURACY: f64 = 0.001;

impl MeasuredPath {
    pub fn new(path: BezPath) -> Self {
        Self {
            path,
            lengths: OnceCell::new(),
        }
    }

    fn lengths(&self) -> &(Vec<f64>, f64) {
        self.lengths.get_or_init(|| {
            let lengths = self
                .path
                .segments()
                .map(|s| s.arclen(ACCURACY))
                .collect::<Vec<_>>();
            let total = lengths.iter().sum();
            (lengths, total)
        })
    }

    fn point_at(&self, fraction: f64) -> Option<Point> {
        let first = self.path.elements().first()?.end_point()?;
        let (lengths, total) = self.lengths();
        if *total == 0. || fraction <= 0. {
            return Some(first);
        }
        let mut remaining = fraction * total;
        let mut last = first;
        for (segment, &length) in self.path.segments().zip(lengths) {
            if length > 0. && remaining < length {
                return Some(segment.eval(segment.inv_arclen(remaining, ACCURACY)));
            }
            last = segment.end();
            remaining -= length;
        }
        Some(last)
    }

    pub fn trim(&self, start: f64, end: f64) -> BezPath {
        let (lengths, total) = self.lengths();
        let mut result = BezPath::new();
        let mut offset = 0.;
        for (segment, length) in self.path.segments().zip(lengths.iter().copied()) {
            let from = (start * total - offset).max(0.);
            let to = (end * total - offset).min(length);
            offset += length;
            if from >= to {
                continue;
            }
            let part = segment
                .subsegment(segment.inv_arclen(from, ACCURACY)..segment.inv_arclen(to, ACCURACY));
            if result.elements().is_empty() {
                result.move_to(part.start());
            }
            result.push(part.as_path_el());
        }
        result
    }
}

/// Offset from the placement center at the given percentage of the path.
pub(crate) fn offset_at(data: &str, progress: f64, width: f64, height: f64) -> Option<Point> {
    let scale = Affine::scale_non_uniform(width / PATH_EXTENT, height / PATH_EXTENT);
    let path = scale * geometry(data)?;
    if !path.is_finite() {
        return None;
    }
    let point = MeasuredPath::new(path).point_at((progress / 100.).clamp(0., 1.));
    Some(point.map_or(Point::ORIGIN, |p| {
        Point::new(p.x - width / 2., p.y - height / 2.)
    }))
}

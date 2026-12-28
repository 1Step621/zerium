//! Parsed outlines and lazily measured segments shared across style changes.
use kurbo::{BezPath, PathEl};
use resvg::tiny_skia::{Path, PathBuilder};

use crate::engine::input::MediaError;
use zerium_core::property::path as svg;

// Keep normalized geometry across color, size and stroke-range changes.
// Entries are keyed by the SVG data alone and evicted least recently used first.
#[derive(Default)]
pub(super) struct GeometryCache {
    entries: Vec<(String, Geometry)>,
}

impl GeometryCache {
    pub(super) fn get(&mut self, data: &str) -> Result<&Geometry, MediaError> {
        if let Some(index) = self.entries.iter().position(|(key, _)| key == data) {
            self.entries[..=index].rotate_right(1);
        } else {
            const CAPACITY: usize = 16;
            let path = svg::geometry(data)
                .ok_or_else(|| MediaError::InvalidInput("invalid SVG path".into()))?;
            let full = skia_path(&path);
            self.entries.truncate(CAPACITY - 1);
            self.entries.insert(
                0,
                (
                    data.to_owned(),
                    Geometry {
                        path: svg::MeasuredPath::new(path),
                        full,
                    },
                ),
            );
        }
        Ok(&self.entries[0].1)
    }
}

fn skia_path(path: &BezPath) -> Option<Path> {
    let mut builder = PathBuilder::new();
    for el in path.iter() {
        match el {
            PathEl::MoveTo(p) => builder.move_to(p.x as f32, p.y as f32),
            PathEl::LineTo(p) => builder.line_to(p.x as f32, p.y as f32),
            PathEl::QuadTo(a, p) => builder.quad_to(a.x as f32, a.y as f32, p.x as f32, p.y as f32),
            PathEl::CurveTo(a, b, p) => builder.cubic_to(
                a.x as f32, a.y as f32, b.x as f32, b.y as f32, p.x as f32, p.y as f32,
            ),
            PathEl::ClosePath => builder.close(),
        }
    }
    builder.finish()
}

pub(super) struct Geometry {
    path: svg::MeasuredPath,
    pub(super) full: Option<Path>,
}

impl Geometry {
    pub(super) fn stroke(&self, start: f64, end: f64) -> Option<Path> {
        if start == 0. && end == 1. {
            return self.full.clone();
        }
        skia_path(&self.path.trim(start, end))
    }
}

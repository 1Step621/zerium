use std::rc::Rc;

use gpui::{Bounds, Context, CursorStyle, Hsla, Pixels, Point, div, point, prelude::*, px, size};
use kurbo::{Affine, BezPath, Point as Vertex, Vec2};
use zerium_core::{
    project::{
        EffectInstanceId, ProjectResolution, ScalarAddress, TimelineEditor, TimelineItem,
        ValueEdit, ValueEditTarget,
    },
    property::{PropertySchema, ScalarValue},
    time::Frame,
};

use crate::ui::panels::preview::Preview;

mod editing;
mod handle;
mod model;
mod motion;
mod operation;
mod path;
mod render;
mod snap;

use editing::Drag;
use handle::{DragAxes, Handle, HandleTarget, Hit, ValueBinding, ValueKind};
use operation::Operation;
use snap::Snap;

#[derive(Default)]
struct PreviewEditorOverlay {
    handles: Vec<Handle>,
    paths: Vec<Rc<path::PathEditor>>,
    bounds: Option<kurbo::Rect>,
    points: Vec<Vertex>,
    guides: Vec<BezPath>,
}

pub(in crate::ui::panels::preview) struct PreviewEditorDrag {
    drag: Drag,
    frame: Frame,
    start: Vertex,
    to_screen: Affine,
    edit: ValueEdit,
    snap: Option<Snap>,
}

/// Map composition coordinates (origin at the center) to window pixels.
fn scene_to_screen(bounds: Bounds<Pixels>, resolution: ProjectResolution) -> Affine {
    Affine::translate(vertex(bounds.center()).to_vec2())
        * Affine::scale_non_uniform(
            f32::from(bounds.size.width) as f64 / resolution.width() as f64,
            f32::from(bounds.size.height) as f64 / resolution.height() as f64,
        )
}

fn vertex(p: Point<Pixels>) -> Vertex {
    Vertex::new(f32::from(p.x) as f64, f32::from(p.y) as f64)
}

fn pixels(p: Vertex) -> Point<Pixels> {
    point(px(p.x as f32), px(p.y as f32))
}

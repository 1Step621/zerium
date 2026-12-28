//! Rasterization and pixel conversion for SVG files and path textures.
use resvg::{tiny_skia, usvg};

use super::input::VisualFrame;

pub(super) fn rasterize(tree: &usvg::Tree, width: u32, height: u32) -> Option<VisualFrame> {
    let scale_x = width as f32 / tree.size().width();
    let scale_y = height as f32 / tree.size().height();
    if !scale_x.is_finite() || !scale_y.is_finite() {
        return None;
    }
    let mut pixmap = tiny_skia::Pixmap::new(width, height)?;
    resvg::render(
        tree,
        tiny_skia::Transform::from_scale(scale_x, scale_y),
        &mut pixmap.as_mut(),
    );
    Some(into_frame(pixmap))
}

pub(super) fn into_frame(pixmap: tiny_skia::Pixmap) -> VisualFrame {
    VisualFrame::rgba(pixmap.width(), pixmap.height(), pixmap.take_demultiplied())
}

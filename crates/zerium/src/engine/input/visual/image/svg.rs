use std::{
    fs,
    path::Path,
    sync::{Arc, OnceLock},
};

use resvg::usvg;
use zerium_core::{
    media::{MediaKind, MediaMetadata},
    time::Time,
};

use crate::engine::input::{MediaError, RasterSize, VisualFrame};

pub(in crate::engine::input) fn probe(path: &Path) -> Result<MediaMetadata, MediaError> {
    let tree = read_tree(path)?;
    let width = dimension(tree.size().width())?;
    let height = dimension(tree.size().height())?;
    Ok(MediaMetadata {
        duration: Time::ZERO,
        kind: MediaKind::Image { width, height },
    })
}

fn dimension(value: f32) -> Result<u32, MediaError> {
    if !value.is_finite() || value <= 0. || value > u32::MAX as f32 {
        return Err(MediaError::External("Invalid SVG size".into()));
    }
    Ok(value.round().max(1.) as u32)
}

pub(super) fn read_tree(path: &Path) -> Result<usvg::Tree, MediaError> {
    let data = fs::read(path).map_err(|error| {
        MediaError::External(format!("Failed to open SVG '{}': {error}", path.display()))
    })?;
    let options = usvg::Options {
        resources_dir: path.parent().map(Path::to_path_buf),
        fontdb: system_fonts().clone(),
        ..usvg::Options::default()
    };
    usvg::Tree::from_data(&data, &options).map_err(|error| {
        MediaError::External(format!("Failed to load SVG '{}': {error}", path.display()))
    })
}

fn system_fonts() -> &'static Arc<usvg::fontdb::Database> {
    static FONTS: OnceLock<Arc<usvg::fontdb::Database>> = OnceLock::new();
    FONTS.get_or_init(|| {
        let mut fonts = usvg::fontdb::Database::new();
        fonts.load_system_fonts();
        Arc::new(fonts)
    })
}

pub(super) fn render(tree: &usvg::Tree, size: RasterSize) -> Result<Arc<VisualFrame>, MediaError> {
    let frame = crate::engine::svg::rasterize(tree, size.width, size.height)
        .ok_or_else(|| MediaError::External("Failed to rasterize SVG".into()))?;
    Ok(Arc::new(frame))
}

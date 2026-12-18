use std::{
    fs,
    path::Path,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};

use resvg::{tiny_skia, usvg};
use zerium_core::{
    media::{MediaKind, MediaMetadata},
    time::Time,
};

use crate::engine::input::{FrameCache, MediaError, RasterSize, VisualFrame};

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

fn read_tree(path: &Path) -> Result<usvg::Tree, MediaError> {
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

pub(in crate::engine::input::visual) struct SvgDecodeSession {
    tree: usvg::Tree,
    cached: FrameCache<RasterSize>,
}

impl SvgDecodeSession {
    pub(in crate::engine::input::visual) fn open(path: &Path) -> Result<Self, MediaError> {
        Ok(Self {
            tree: read_tree(path)?,
            cached: FrameCache::new(),
        })
    }

    pub(in crate::engine::input::visual) fn render(
        &mut self,
        size: RasterSize,
        cancelled: &AtomicBool,
    ) -> Result<Arc<VisualFrame>, MediaError> {
        if cancelled.load(Ordering::Relaxed) {
            return Err(MediaError::Cancelled);
        }
        if size.max_width == 0 || size.max_height == 0 {
            return Err(MediaError::External("Invalid SVG render size".into()));
        }
        self.cached.get_or_render(size, |size| {
            let mut pixmap = tiny_skia::Pixmap::new(size.max_width, size.max_height)
                .ok_or_else(|| MediaError::External("Failed to allocate SVG render area".into()))?;
            let scale_x = size.max_width as f32 / self.tree.size().width();
            let scale_y = size.max_height as f32 / self.tree.size().height();
            if !scale_x.is_finite() || !scale_y.is_finite() {
                return Err(MediaError::External("Invalid SVG scale factor".into()));
            }
            resvg::render(
                &self.tree,
                tiny_skia::Transform::from_scale(scale_x, scale_y),
                &mut pixmap.as_mut(),
            );
            if cancelled.load(Ordering::Relaxed) {
                return Err(MediaError::Cancelled);
            }
            // tiny-skia stores premultiplied RGBA; media textures use straight alpha.
            let mut rgba = pixmap.take();
            for pixel in rgba.as_chunks_mut::<4>().0 {
                let alpha = u32::from(pixel[3]);
                if alpha == 0 {
                    pixel[..3].fill(0);
                } else if alpha < 255 {
                    for channel in &mut pixel[..3] {
                        *channel = ((u32::from(*channel) * 255 + alpha / 2) / alpha).min(255) as u8;
                    }
                }
            }
            Ok(Arc::new(VisualFrame::rgba(
                size.max_width,
                size.max_height,
                rgba,
            )))
        })
    }
}

//! Surface keys and raster extents resolved during planning.
use std::sync::Arc;

use crate::engine::{
    input::VisualFrame,
    processing::visual::{
        gpu::plan::{RenderNode, RenderNodeIdentity, RenderNodeKind},
        scene::{RasterGrid, RenderError, RenderSize, SurfaceRect},
    },
};

/// The raster is resolved once, before lookup, allocation, or uniform creation.
#[derive(Clone, Copy)]
pub(crate) struct SurfaceRaster {
    rect: SurfaceRect,
    size: RenderSize,
    grid: RasterGrid,
}

impl SurfaceRaster {
    pub(crate) fn rect(self) -> SurfaceRect {
        self.rect
    }

    pub(crate) fn size(self) -> RenderSize {
        self.size
    }

    pub(crate) fn grid(self) -> RasterGrid {
        self.grid
    }

    fn new(bounds: SurfaceRect, grid: RasterGrid, limit: u32) -> Result<Self, RenderError> {
        let (rect, size) = bounds.pixel_aligned(grid).ok_or_else(|| {
            RenderError::ResourceLimit("render surface bounds cannot be rasterized".into())
        })?;
        if size.width > limit || size.height > limit {
            return Err(RenderError::ResourceLimit(format!(
                "render surface {}x{} exceeds GPU limit {limit}",
                size.width, size.height
            )));
        }
        Ok(Self { rect, size, grid })
    }
}

/// What a consumer needs, distinct from a node's complete logical image.
#[derive(Clone, Copy)]
pub(super) struct RenderRequest {
    pub(super) bounds: SurfaceRect,
    pub(super) grid: RasterGrid,
}

/// The only allocation decision accepted by surface encoding. Native frames
/// retain their source raster; all other nodes carry a validated raster extent.
#[derive(Clone, Copy)]
pub(super) enum SurfaceOutput<'a> {
    NativeFrame { frame: &'a Arc<VisualFrame> },
    Raster(SurfaceRaster),
}

impl<'a> SurfaceOutput<'a> {
    pub(super) fn resolve(
        node: &'a RenderNode,
        request: RenderRequest,
        limit: u32,
    ) -> Result<Option<Self>, RenderError> {
        if !request.bounds.is_valid() || !request.grid.is_valid() {
            return Err(RenderError::ResourceLimit("invalid image request".into()));
        }
        let Some(visible_bounds) = node.bounds.intersection(request.bounds) else {
            return Ok(None);
        };
        let bounds = match &node.kind {
            RenderNodeKind::Frame { frame } => {
                return Ok(Some(Self::NativeFrame { frame }));
            }
            // Shader nodes finish their complete logical image. Composition
            // and view nodes select coverage for this consumer.
            RenderNodeKind::Item { .. } | RenderNodeKind::Pass { .. } => node.bounds,
            _ => visible_bounds,
        };
        Ok(Some(Self::Raster(SurfaceRaster::new(
            bounds,
            request.grid,
            limit,
        )?)))
    }

    pub(super) fn key(self, node: RenderNodeIdentity) -> SurfaceKey {
        let raster = match self {
            Self::NativeFrame { .. } => None,
            Self::Raster(raster) => Some(RasterKey {
                rect: raster.rect.key(),
                size: [raster.size.width, raster.size.height],
                grid: raster.grid.key(),
            }),
        };
        SurfaceKey { node, raster }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct RasterKey {
    rect: [u64; 4],
    size: [u32; 2],
    grid: [u64; 4],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct SurfaceKey {
    node: RenderNodeIdentity,
    raster: Option<RasterKey>,
}

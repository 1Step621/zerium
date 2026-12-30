//! SVG path textures use the same 0..100 coordinates as the preview editor.
mod geometry;

use std::sync::Arc;

use resvg::tiny_skia::{FillRule, LineCap, LineJoin, Paint, Pixmap, Stroke, Transform};
use zerium_core::{
    plugin::PathStyle,
    project::{ProjectResolution, SampledProperties},
    property::{PropertyCoord, path::PATH_EXTENT},
};

use self::geometry::GeometryCache;
use super::{DecodedFrame, FrameContext, RasterSize, VisualFrame};
use crate::engine::{input::MediaError, svg};

#[derive(PartialEq, Eq, Hash)]
pub(crate) struct PathSignature {
    data: String,
    pub(super) size: RasterSize,
    fill: [u8; 4],
    stroke: [u8; 4],
    // Hash exact sampled values, independent of the item's placement.
    stroke_width_px: u32,
    start: u32,
    end: u32,
}

impl PathSignature {
    pub(super) fn new(
        path: &str,
        style: &PathStyle,
        properties: &SampledProperties,
        target: RasterSize,
        resolution: ProjectResolution,
    ) -> Result<Self, MediaError> {
        let missing = || MediaError::InvalidInput(format!("invalid path input '{path}'"));
        let get = |id: &str| properties.get(id).ok_or_else(missing);
        let number = |id: &str| get(id)?.as_f32().ok_or_else(missing);
        let color = |id: &str| {
            get(id)?
                .as_color()
                .map(|rgba| rgba.map(|value| (value.clamp(0., 1.) * 255.).round() as u8))
                .ok_or_else(missing)
        };
        let scale_x = target.width as f32 / resolution.width() as f32;
        let scale_y = target.height as f32 / resolution.height() as f32;
        let dimension = |index, scale: f32| {
            let value = properties
                .get_at(&style.size, PropertyCoord::new(0, index))
                .and_then(|v| v.as_f32())
                .ok_or_else(missing)?;
            Ok::<_, MediaError>((value.abs() * scale).ceil().max(1.) as u32)
        };
        let size = RasterSize {
            width: dimension(0, scale_x)?,
            height: dimension(1, scale_y)?,
        };
        size.check_allocation()?;
        let fill = if get(&style.fill_enabled)?.as_bool().ok_or_else(missing)? {
            color(&style.fill_color)?
        } else {
            [0; 4]
        };
        Ok(Self {
            data: get(path)?.as_path_data().ok_or_else(missing)?.to_owned(),
            size,
            fill,
            stroke: color(&style.color)?,
            // Only the render scale changes the pen width, never the item's size.
            stroke_width_px: (number(&style.width)?.max(0.) * scale_x.min(scale_y)).to_bits(),
            start: number(&style.stroke_start)?.clamp(0., 100.).to_bits(),
            end: number(&style.stroke_end)?.clamp(0., 100.).to_bits(),
        })
    }
}

#[derive(Default)]
pub(super) struct PathProducer {
    geometry: GeometryCache,
}

impl PathProducer {
    pub(super) fn produce(
        &mut self,
        signature: &PathSignature,
        context: &FrameContext<'_>,
    ) -> Result<DecodedFrame, MediaError> {
        context.still(|| self.render(signature, context))
    }

    fn render(
        &mut self,
        signature: &PathSignature,
        context: &FrameContext<'_>,
    ) -> Result<Arc<VisualFrame>, MediaError> {
        let [start, end] =
            [signature.start, signature.end].map(|v| f64::from(f32::from_bits(v)) / 100.);
        let width = f32::from_bits(signature.stroke_width_px);
        let path = self.geometry.get(&signature.data)?;
        let RasterSize {
            width: w,
            height: h,
        } = signature.size;
        context.check_cancelled()?;
        let mut pixmap = Pixmap::new(w, h)
            .ok_or_else(|| MediaError::ResourceLimit("cannot allocate path texture".into()))?;
        let scale =
            Transform::from_scale(w as f32 / PATH_EXTENT as f32, h as f32 / PATH_EXTENT as f32);
        if signature.fill[3] != 0
            && let Some(fill) = &path.full
        {
            pixmap.fill_path(fill, &paint(signature.fill), FillRule::Winding, scale, None);
        }
        if signature.stroke[3] != 0 && width > 0. && start < end {
            context.check_cancelled()?;
            let line = path.stroke(start, end);
            // Scale the centerline first so the pen stays round on a non-square item.
            if let Some(line) = line.and_then(|line| line.transform(scale)) {
                let stroke = Stroke {
                    width,
                    line_cap: LineCap::Round,
                    line_join: LineJoin::Round,
                    ..Stroke::default()
                };
                pixmap.stroke_path(
                    &line,
                    &paint(signature.stroke),
                    &stroke,
                    Transform::identity(),
                    None,
                );
            }
        }
        context.check_cancelled()?;
        Ok(Arc::new(svg::into_frame(pixmap)))
    }
}

fn paint([r, g, b, a]: [u8; 4]) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color_rgba8(r, g, b, a);
    paint
}

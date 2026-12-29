//! CPU data layouts consumed by shader storage and uniform buffers.

use bytemuck::{Pod, Zeroable};
use zerium_core::project::BlendMode;

use crate::engine::processing::visual::scene::{RenderSize, RenderView, SurfaceRect};

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub(crate) struct GpuItem {
    pub(crate) property_offset: u32,
    pub(crate) property_size: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub(crate) struct GpuSurface {
    pub(crate) output_size: [f32; 2],
    pub(crate) composition_size: [f32; 2],
    pub(crate) surface_min: [f32; 2],
    pub(crate) surface_size: [f32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub(crate) struct GpuPass {
    pub(crate) property_offset: u32,
    pub(crate) property_size: u32,
    pub(crate) sample_index: u32,
    pub(crate) sample_count: u32,
    pub(crate) frame_offset: f32,
    pub(crate) sample_progress: f32,
    pub(crate) composition_size: [f32; 2],
    pub(crate) surface_min: [f32; 2],
    pub(crate) surface_size: [f32; 2],
    pub(crate) output_size: [u32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub(crate) struct GpuImage {
    pub(crate) bounds_min: [f32; 2],
    pub(crate) bounds_size: [f32; 2],
    pub(crate) raster_min: [f32; 2],
    pub(crate) raster_size: [f32; 2],
    pub(crate) density: [f32; 2],
    pub(crate) padding: [f32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub(crate) struct GpuLayer {
    pub(crate) image: GpuImage,
    pub(crate) size: [u32; 2],
    pub(crate) frame_offset: f32,
    pub(crate) padding: u32,
}

impl GpuImage {
    pub(crate) fn new(bounds: SurfaceRect, raster: SurfaceRect, size: RenderSize) -> Self {
        let raster_size = raster.extent().map(|value| value as f32);
        Self {
            bounds_min: bounds.min.map(|value| value as f32),
            bounds_size: bounds.extent().map(|value| value as f32),
            raster_min: raster.min.map(|value| value as f32),
            raster_size,
            density: [
                size.width as f32 / raster_size[0],
                size.height as f32 / raster_size[1],
            ],
            padding: [0.; 2],
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub(crate) struct GpuComposite {
    pub(crate) input_size: [u32; 2],
    pub(crate) output_size: [u32; 2],
    pub(crate) source_x: [f32; 4],
    pub(crate) source_y: [f32; 4],
    // Axis-aligned source-texel footprint of one output pixel.
    pub(crate) footprint: [f32; 2],
    pub(crate) copy_pixels: u32,
    pub(crate) _padding: u32,
    pub(crate) blend_mode: [u32; 4],
}

impl GpuComposite {
    pub(crate) fn new(
        input_size: RenderSize,
        input: SurfaceRect,
        output_size: RenderSize,
        output: SurfaceRect,
        view: RenderView,
        blend_mode: BlendMode,
    ) -> Self {
        let inverse = view.inverse_transform();
        let input_extent = input.extent();
        let output_extent = output.extent();
        let row = |axis: usize| {
            let density =
                f64::from([input_size.width, input_size.height][axis]) / input_extent[axis];
            [
                (inverse[axis][0] * output_extent[0] * density / f64::from(output_size.width))
                    as f32,
                (inverse[axis][1] * output_extent[1] * density / f64::from(output_size.height))
                    as f32,
                ((inverse[axis][2]
                    + inverse[axis][0] * output.min[0]
                    + inverse[axis][1] * output.min[1]
                    - input.min[axis])
                    * density) as f32,
                0.,
            ]
        };
        let source_x = row(0);
        let source_y = row(1);
        let footprint = [
            (source_x[0].abs() + source_x[1].abs()).max(1.),
            (source_y[0].abs() + source_y[1].abs()).max(1.),
        ];
        let copy_pixels = input_size == output_size
            && source_x[..3] == [1., 0., 0.]
            && source_y[..3] == [0., 1., 0.];
        Self {
            input_size: [input_size.width, input_size.height],
            output_size: [output_size.width, output_size.height],
            source_x,
            source_y,
            footprint,
            copy_pixels: u32::from(copy_pixels),
            _padding: 0,
            blend_mode: [blend_mode as u32, 0, 0, 0],
        }
    }
}

//! GPU device creation, frame planning, and consumer rendering sessions.

use crate::engine::processing::visual::scene::RenderSize;
pub(crate) mod device;
mod plan;
pub(crate) mod session;

/// All blending and effects operate in scene-linear light with enough headroom
/// for grading and glow. Conversion to display encoding happens only in the final pass.
pub(crate) const SCENE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
pub(crate) const OUTPUT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

/// Image and text bytes are display-encoded sRGB. Sampling this format performs
/// the input transfer-function decode into scene-linear shader values.
const INPUT_FRAME_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
const PROPERTY_WORD_SIZE: usize = size_of::<u32>();

impl From<&wgpu::TextureView> for RenderSize {
    fn from(view: &wgpu::TextureView) -> Self {
        let texture = view.texture();
        Self {
            width: texture.width(),
            height: texture.height(),
        }
    }
}

fn surface_size_bytes(size: RenderSize) -> usize {
    let bytes = SCENE_FORMAT
        .block_copy_size(None)
        .expect("scene color format is uncompressed");
    (size.width as usize)
        .saturating_mul(size.height as usize)
        .saturating_mul(bytes as usize)
}

pub(crate) fn texture_2d(
    device: &wgpu::Device,
    size: RenderSize,
    format: wgpu::TextureFormat,
    usage: wgpu::TextureUsages,
    label: &str,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: size.width,
            height: size.height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
    })
}

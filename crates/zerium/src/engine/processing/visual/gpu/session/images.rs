//! Bind individual images and pack only shader-referenced sequences into
//! a portable 2D array. Each named sequence has a contiguous range of layers.
use wgpu::util::DeviceExt;

use super::{FrameResources, LiveSurface, RenderError, RenderSession, SCENE_FORMAT};
use crate::engine::processing::visual::{
    gpu::{
        device::interface::{GpuImage, GpuLayer},
        plan::{ImageValue, execution::PlannedImage, surfaces::ImageGeometry},
    },
    scene::InputImage,
};
use zerium_shader::{
    IMAGE_SAMPLER_BINDING, ImageBinding, SEQUENCE_METADATA_BINDING, SEQUENCE_TEXTURE_BINDING,
};

impl ImageGeometry {
    fn info(self) -> GpuImage {
        GpuImage::new(self.bounds, self.rect, self.size)
    }

    fn layer(self, frame_offset: f32) -> GpuLayer {
        GpuLayer {
            image: self.info(),
            size: [self.size.width, self.size.height],
            frame_offset,
            padding: 0,
        }
    }
}

pub(super) fn array_view(texture: &wgpu::Texture) -> wgpu::TextureView {
    texture.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::D2Array),
        ..Default::default()
    })
}

fn upload_layers(
    layers: &[(&wgpu::TextureView, GpuLayer)],
    device: &wgpu::Device,
    encoder: &mut wgpu::CommandEncoder,
) -> Result<Option<wgpu::TextureView>, RenderError> {
    if layers.is_empty() {
        return Ok(None);
    }
    let size = wgpu::Extent3d {
        width: layers.iter().map(|(_, info)| info.size[0]).max().unwrap(),
        height: layers.iter().map(|(_, info)| info.size[1]).max().unwrap(),
        depth_or_array_layers: layers.len() as u32,
    };
    let memory = device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("zerium-image-sequences"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: SCENE_FORMAT,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    if let Some(error) = pollster::block_on(memory.pop()) {
        return Err(RenderError::ResourceLimit(format!(
            "cannot allocate {} image layers of {}x{}: {error}",
            size.depth_or_array_layers, size.width, size.height
        )));
    }
    for (index, (source, info)) in layers.iter().enumerate() {
        if info.image.bounds_size.iter().any(|&length| length <= 0.) {
            continue;
        }
        let mut dest = texture.as_image_copy();
        dest.origin.z = index as u32;
        encoder.copy_texture_to_texture(
            source.texture().as_image_copy(),
            dest,
            wgpu::Extent3d {
                width: info.size[0],
                height: info.size[1],
                depth_or_array_layers: 1,
            },
        );
    }
    Ok(Some(array_view(&texture)))
}

impl RenderSession {
    pub(super) fn image_bind_group(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        images: &[PlannedImage],
        live: &[Option<LiveSurface>],
        frame: &FrameResources,
    ) -> Result<wgpu::BindGroup, RenderError> {
        let device = &self.shared.gpu.device;
        let image_size = size_of::<GpuImage>();
        let stride = image_size
            .next_multiple_of(device.limits().min_uniform_buffer_offset_alignment as usize);
        let bindings = ImageBinding::all();
        let layer_start = (stride * bindings.len())
            .next_multiple_of(device.limits().min_storage_buffer_offset_alignment as usize);
        let mut layers = Vec::new();
        let mut metadata = vec![0; layer_start];
        let mut views = bindings.map(|_| &frame.transparent);
        // Pixel layers come first, keeping their storage indices equal to the
        // texture array indices. Layout-only ranges follow in the same buffer.
        let mut layer_count = 0u32;
        for image in images
            .iter()
            .filter(|i| matches!(i.value, ImageValue::Pixels(_)))
            .chain(
                images
                    .iter()
                    .filter(|i| !matches!(i.value, ImageValue::Pixels(_))),
            )
        {
            let slot = image.binding.index();
            let offset = slot * stride;
            let mut range = |count: u32| {
                let data = [layer_count, count];
                metadata[offset..offset + size_of_val(&data)]
                    .copy_from_slice(bytemuck::bytes_of(&data));
            };
            match &image.value {
                ImageValue::Count(count) => range(*count),
                ImageValue::Metadata(InputImage::Single(info)) => {
                    metadata[offset..offset + image_size]
                        .copy_from_slice(bytemuck::bytes_of(&info.info()));
                }
                ImageValue::Pixels(InputImage::Single(node)) => {
                    let image = node.resolve(live);
                    let info = GpuImage::new(image.bounds, image.rect, image.size());
                    metadata[offset..offset + image_size]
                        .copy_from_slice(bytemuck::bytes_of(&info));
                    views[slot] = image.texture;
                }
                ImageValue::Pixels(InputImage::Sequence(samples)) => {
                    range(samples.len() as u32);
                    for sample in samples.iter() {
                        let image = sample.input.resolve(live);
                        let layer = ImageGeometry {
                            bounds: image.bounds,
                            rect: image.rect,
                            size: image.size(),
                        }
                        .layer(sample.frame_offset);
                        layers.push((image.texture, layer));
                        metadata.extend_from_slice(bytemuck::bytes_of(&layer));
                    }
                    layer_count += samples.len() as u32;
                }
                ImageValue::Metadata(InputImage::Sequence(samples)) => {
                    range(samples.len() as u32);
                    for sample in samples.iter() {
                        metadata.extend_from_slice(bytemuck::bytes_of(
                            &sample.input.layer(sample.frame_offset),
                        ));
                    }
                    layer_count += samples.len() as u32;
                }
            }
        }
        let array = upload_layers(&layers, device, encoder)?;
        if layer_count == 0 {
            metadata.resize(layer_start + size_of::<GpuLayer>(), 0);
        }
        let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("zerium-image-metadata"),
            contents: &metadata,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::STORAGE,
        });
        let mut entries = Vec::new();
        for (binding, view) in bindings.into_iter().zip(views) {
            let offset = binding.index() * stride;
            entries.push(wgpu::BindGroupEntry {
                binding: binding.texture(),
                resource: wgpu::BindingResource::TextureView(view),
            });
            entries.push(wgpu::BindGroupEntry {
                binding: binding.metadata(),
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &buffer,
                    offset: offset as u64,
                    size: std::num::NonZeroU64::new(image_size as u64),
                }),
            });
        }
        entries.push(wgpu::BindGroupEntry {
            binding: SEQUENCE_TEXTURE_BINDING,
            resource: wgpu::BindingResource::TextureView(
                array.as_ref().unwrap_or(&frame.empty_layers),
            ),
        });
        entries.push(wgpu::BindGroupEntry {
            binding: SEQUENCE_METADATA_BINDING,
            resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                buffer: &buffer,
                offset: layer_start as u64,
                size: None,
            }),
        });
        entries.push(wgpu::BindGroupEntry {
            binding: IMAGE_SAMPLER_BINDING,
            resource: wgpu::BindingResource::Sampler(&self.shared.sampler),
        });
        Ok(self
            .shared
            .gpu
            .device
            .create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("zerium-image-inputs"),
                layout: &self.shared.layouts.capability,
                entries: &entries,
            }))
    }
}

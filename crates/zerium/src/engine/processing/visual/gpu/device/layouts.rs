//! Binding layouts and pipeline interfaces of one render device.
use std::num::NonZeroU64;

use wgpu::{BindGroupLayoutEntry, BindingType, BufferBindingType, ShaderStages};
use zerium_shader::{
    IMAGE_SAMPLER_BINDING, ImageBinding, SEQUENCE_METADATA_BINDING, SEQUENCE_TEXTURE_BINDING,
};

use crate::engine::processing::visual::gpu::{
    PROPERTY_WORD_SIZE, SCENE_FORMAT,
    device::interface::{GpuComposite, GpuImage, GpuItem, GpuLayer, GpuPass, GpuSurface},
};

pub(crate) struct RenderLayouts {
    pub(crate) item: wgpu::BindGroupLayout,
    pub(crate) capability: wgpu::BindGroupLayout,
    pub(crate) pass: wgpu::BindGroupLayout,
    pub(crate) compute: wgpu::BindGroupLayout,
    pub(crate) composite: wgpu::BindGroupLayout,
    pub(crate) backdrop: wgpu::BindGroupLayout,
    pub(crate) frame: wgpu::BindGroupLayout,
    pub(crate) item_pipeline: wgpu::PipelineLayout,
    pub(crate) pass_pipeline: wgpu::PipelineLayout,
    pub(crate) compute_pipeline: wgpu::PipelineLayout,
    pub(crate) composite_pipeline: wgpu::PipelineLayout,
    pub(crate) blend_pipeline: wgpu::PipelineLayout,
    pub(crate) frame_pipeline: wgpu::PipelineLayout,
}

impl RenderLayouts {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let group = |label: &str, entries: &[BindGroupLayoutEntry]| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some(label),
                entries,
            })
        };
        let pipeline = |label: &str, bind_group_layouts: &[Option<&wgpu::BindGroupLayout>]| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts,
                immediate_size: 0,
            })
        };
        let buffer = |ty, size| BindingType::Buffer {
            ty,
            has_dynamic_offset: false,
            min_binding_size: NonZeroU64::new(size as u64),
        };
        let uniform = |size| buffer(BufferBindingType::Uniform, size);
        let words = buffer(
            BufferBindingType::Storage { read_only: true },
            PROPERTY_WORD_SIZE,
        );
        let texture = BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        };
        let sampler = BindingType::Sampler(wgpu::SamplerBindingType::Filtering);
        let raster = ShaderStages::VERTEX_FRAGMENT;
        let fragment = ShaderStages::FRAGMENT;
        let all = raster | ShaderStages::COMPUTE;

        let item = group(
            "zerium-item-bind-group-layout",
            &[
                binding(
                    0,
                    raster,
                    buffer(
                        BufferBindingType::Storage { read_only: true },
                        size_of::<GpuItem>(),
                    ),
                ),
                binding(1, raster, words),
                binding(2, raster, uniform(size_of::<GpuSurface>())),
            ],
        );
        let mut capability_entries = Vec::new();
        for image in ImageBinding::all() {
            capability_entries.push(binding(image.texture(), all, texture));
            capability_entries.push(binding(
                image.metadata(),
                all,
                uniform(size_of::<GpuImage>()),
            ));
        }
        capability_entries.push(binding(IMAGE_SAMPLER_BINDING, all, sampler));
        capability_entries.push(binding(
            SEQUENCE_TEXTURE_BINDING,
            all,
            BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2Array,
                multisampled: false,
            },
        ));
        capability_entries.push(binding(
            SEQUENCE_METADATA_BINDING,
            all,
            buffer(
                BufferBindingType::Storage { read_only: true },
                size_of::<GpuLayer>(),
            ),
        ));
        let capability = group("zerium-capability-input-layout", &capability_entries);
        let globals = binding(0, all, uniform(size_of::<GpuPass>()));
        let properties = binding(1, all, words);
        let pass = group("zerium-pass-layout", &[globals, properties]);
        let compute = group(
            "zerium-compute-pass-layout",
            &[
                globals,
                properties,
                binding(
                    2,
                    ShaderStages::COMPUTE,
                    BindingType::StorageTexture {
                        access: wgpu::StorageTextureAccess::WriteOnly,
                        format: SCENE_FORMAT,
                        view_dimension: wgpu::TextureViewDimension::D2,
                    },
                ),
            ],
        );
        let image = binding(0, fragment, texture);
        let image_sampler = binding(1, fragment, sampler);
        let composite = group(
            "zerium-composite-bind-group-layout",
            &[
                image,
                image_sampler,
                binding(2, fragment, uniform(size_of::<GpuComposite>())),
            ],
        );
        let backdrop = group("zerium-backdrop-bind-group-layout", &[image]);
        let frame = group("zerium-frame-image-layout", &[image, image_sampler]);

        Self {
            item_pipeline: pipeline(
                "zerium-frame-pipeline-layout",
                &[Some(&item), Some(&capability)],
            ),
            pass_pipeline: pipeline(
                "zerium-effect-pipeline-layout",
                &[Some(&pass), Some(&capability)],
            ),
            compute_pipeline: pipeline(
                "zerium-compute-pipeline-layout",
                &[Some(&compute), Some(&capability)],
            ),
            composite_pipeline: pipeline("zerium-composite-pipeline-layout", &[Some(&composite)]),
            blend_pipeline: pipeline(
                "zerium-blend-pipeline-layout",
                &[Some(&composite), Some(&backdrop)],
            ),
            frame_pipeline: pipeline("zerium-frame-image-pipeline-layout", &[Some(&frame)]),
            item,
            capability,
            pass,
            compute,
            composite,
            backdrop,
            frame,
        }
    }
}

fn binding(binding: u32, visibility: ShaderStages, ty: BindingType) -> BindGroupLayoutEntry {
    BindGroupLayoutEntry {
        binding,
        visibility,
        ty,
        count: None,
    }
}

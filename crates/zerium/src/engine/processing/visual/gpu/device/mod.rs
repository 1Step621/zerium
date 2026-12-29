//! Build shared bind layouts and built-in rendering pipelines.

use std::{
    collections::{BTreeMap, HashMap},
    sync::Arc,
};

use zerium_shader::{
    EffectShader, EffectShaderId, ImageRead, ItemShaderId, ValidatedPluginShaders, WgslModule,
};

use self::{
    shaders::{
        ComputePipeline, ItemPipeline, compute_pipeline, plugin_raster_pipeline, raster_pipeline,
    },
    video::{RgbaUploadPipeline, VideoPlanePipeline, YuvUploadPipeline},
};
use crate::engine::{
    GpuContext,
    processing::visual::{
        RenderError,
        gpu::{OUTPUT_FORMAT, SCENE_FORMAT},
    },
};

pub(crate) mod interface;
mod layouts;
mod passes;
mod shaders;
mod upload;
pub(crate) use passes::{PassBindings, render_pass};
pub(crate) use upload::FrameTexture;
mod validation;
pub(crate) mod video;

const COMPOSITE: &str = include_str!("wgsl/composite.wgsl");

impl super::plan::ShaderInputs for RenderDevice {
    fn item_inputs(&self, id: &ItemShaderId) -> &[ImageRead] {
        &self.item_pipelines[id].inputs
    }

    fn effect_inputs(&self, id: &EffectShaderId) -> &[ImageRead] {
        &self.effect_pipelines[id].inputs
    }
}

impl RenderDevice {
    pub(crate) fn is_lost(&self) -> bool {
        self.gpu.is_lost()
    }

    pub(crate) fn create(
        gpu: GpuContext,
        shaders: &ValidatedPluginShaders,
    ) -> Result<Arc<Self>, RenderError> {
        let device = &gpu.device;
        let layouts = layouts::RenderLayouts::new(device);
        let composite = WgslModule::parse("zerium.composite", COMPOSITE)?;
        for (id, fragment_entry) in [
            ("zerium.composite", "fragment_main"),
            ("zerium.output_transform", "output_fragment_main"),
            ("zerium.blend", "blend_fragment_main"),
        ] {
            composite.validate_render(id, "vertex_main", fragment_entry, &BTreeMap::new())?;
        }
        let composite_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("zerium-composite-shader"),
            source: wgpu::ShaderSource::Wgsl(COMPOSITE.into()),
        });
        let composite_pipeline = raster_pipeline(
            device,
            &layouts.composite_pipeline,
            &composite_module,
            ["vertex_main", "fragment_main"],
            wgpu::ColorTargetState {
                format: SCENE_FORMAT,
                blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            },
            "zerium-composite_pipeline",
            &[],
        );
        let output_pipeline = raster_pipeline(
            device,
            &layouts.composite_pipeline,
            &composite_module,
            ["vertex_main", "output_fragment_main"],
            wgpu::ColorTargetState {
                format: OUTPUT_FORMAT,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            },
            "zerium-output_pipeline",
            &[],
        );
        let blend_pipeline = raster_pipeline(
            device,
            &layouts.blend_pipeline,
            &composite_module,
            ["vertex_main", "blend_fragment_main"],
            wgpu::ColorTargetState {
                format: SCENE_FORMAT,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            },
            "zerium-blend-pipeline",
            &[],
        );
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("zerium-effect-sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let frame_source = include_str!("wgsl/frame.wgsl");
        let frame_shader = WgslModule::parse("zerium.frame_image", frame_source)?;
        for entry in ["fragment_main", "hdr_to_sdr"] {
            frame_shader.validate_render(
                "zerium.frame_image",
                "vertex_main",
                entry,
                &BTreeMap::new(),
            )?;
        }
        let frame_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("zerium-frame-image-shader"),
            source: wgpu::ShaderSource::Wgsl(frame_source.into()),
        });
        let frame_pipeline = |entry, label| {
            raster_pipeline(
                device,
                &layouts.frame_pipeline,
                &frame_module,
                ["vertex_main", entry],
                wgpu::ColorTargetState {
                    format: SCENE_FORMAT,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                },
                label,
                &[],
            )
        };
        let hdr_to_sdr_pipeline = frame_pipeline("hdr_to_sdr", "zerium-hdr-to-sdr");
        let frame_pipeline = frame_pipeline("fragment_main", "zerium-frame-image-pipeline");
        let rgba_upload = RgbaUploadPipeline::new(device)?;
        let yuv_upload = YuvUploadPipeline::new(device)?;
        let video_planes = VideoPlanePipeline::new(device)?;
        let item_pipelines = shaders
            .items()
            .iter()
            .map(|item| {
                let pipeline = plugin_raster_pipeline(
                    &gpu,
                    &layouts.item_pipeline,
                    item.id().as_str(),
                    item.shader(),
                    Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                )?;
                Ok((
                    item.id().clone(),
                    ItemPipeline {
                        pipeline,
                        vertex_count: item.vertex_count(),
                        inputs: item.inputs.clone(),
                    },
                ))
            })
            .collect::<Result<_, RenderError>>()?;
        let mut effect_pipelines = HashMap::new();
        for effect in shaders.effects() {
            let id = &effect.id;
            let pipeline = match &effect.shader {
                EffectShader::Raster(shader) => EffectPipeline::Raster(plugin_raster_pipeline(
                    &gpu,
                    &layouts.pass_pipeline,
                    id.as_str(),
                    shader,
                    None,
                )?),
                EffectShader::Compute {
                    wgsl,
                    entry,
                    workgroup_size,
                    overrides,
                } => EffectPipeline::Compute(compute_pipeline(
                    &gpu,
                    &layouts.compute_pipeline,
                    id.as_str(),
                    wgsl,
                    entry,
                    *workgroup_size,
                    overrides,
                )?),
            };
            effect_pipelines.insert(
                id.clone(),
                EffectProgram {
                    pipeline,
                    inputs: effect.inputs.clone(),
                },
            );
        }
        Ok(Arc::new(Self {
            gpu,
            layouts,
            item_pipelines,
            effect_pipelines,
            composite_pipeline,
            blend_pipeline,
            output_pipeline,
            frame_pipeline,
            hdr_to_sdr_pipeline,
            sampler,
            rgba_upload,
            yuv_upload,
            video_planes,
        }))
    }

    /// Creates an independent device for export work.
    ///
    /// The preview surface shares its device with the UI thread, whose frame
    /// pacing can stall background submissions. Export owns this device
    /// outright, so its throughput never depends on window state.
    pub(crate) fn create_headless(
        shaders: &ValidatedPluginShaders,
    ) -> Result<Arc<Self>, RenderError> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::PRIMARY,
            flags: wgpu::InstanceFlags::default(),
            memory_budget_thresholds: wgpu::MemoryBudgetThresholds::default(),
            backend_options: wgpu::BackendOptions::default(),
            display: None,
        });
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            force_fallback_adapter: false,
            compatible_surface: None,
            apply_limit_buckets: false,
        }))
        .map_err(|error| {
            RenderError::Backend(format!("export GPU adapter is unavailable: {error}"))
        })?;
        let gpu = GpuContext::request(
            &adapter,
            &wgpu::DeviceDescriptor {
                label: Some("zerium-export-device"),
                required_limits: wgpu::Limits::default(),
                ..Default::default()
            },
        )
        .map_err(|error| {
            RenderError::Backend(format!("export GPU device is unavailable: {error}"))
        })?;
        Self::create(gpu, shaders)
    }
}

struct EffectProgram {
    pipeline: EffectPipeline,
    inputs: Vec<ImageRead>,
}

enum EffectPipeline {
    Raster(wgpu::RenderPipeline),
    Compute(ComputePipeline),
}

/// Immutable GPU state. A single device can cheaply create independent render
/// sessions for preview, export, thumbnails, and background jobs.
pub(crate) struct RenderDevice {
    pub(crate) gpu: GpuContext,
    pub(crate) layouts: layouts::RenderLayouts,
    item_pipelines: HashMap<ItemShaderId, ItemPipeline>,
    effect_pipelines: HashMap<EffectShaderId, EffectProgram>,
    composite_pipeline: wgpu::RenderPipeline,
    blend_pipeline: wgpu::RenderPipeline,
    output_pipeline: wgpu::RenderPipeline,
    frame_pipeline: wgpu::RenderPipeline,
    hdr_to_sdr_pipeline: wgpu::RenderPipeline,
    pub(crate) sampler: wgpu::Sampler,
    rgba_upload: RgbaUploadPipeline,
    yuv_upload: YuvUploadPipeline,
    video_planes: VideoPlanePipeline,
}

impl RenderDevice {
    pub(crate) fn composite_input_bind_group(
        &self,
        input: &wgpu::TextureView,
        info: &wgpu::Buffer,
    ) -> wgpu::BindGroup {
        self.gpu
            .device
            .create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("zerium-dynamic-composite-input"),
                layout: &self.layouts.composite,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(input),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: info.as_entire_binding(),
                    },
                ],
            })
    }
}

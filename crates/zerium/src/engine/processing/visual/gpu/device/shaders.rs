//! Compile validated shader descriptions into device-specific GPU pipelines.

use std::collections::BTreeMap;

use zerium_shader::RasterShader;

use crate::engine::{
    GpuContext,
    processing::visual::{RenderError, gpu::SCENE_FORMAT},
};

fn pipeline_constants(overrides: &BTreeMap<String, f64>) -> Vec<(&str, f64)> {
    overrides
        .iter()
        .map(|(key, value)| (key.as_str(), *value))
        .collect()
}

pub(crate) fn compute_pipeline(
    gpu: &GpuContext,
    layout: &wgpu::PipelineLayout,
    id: &str,
    wgsl: &str,
    entry: &str,
    workgroup_size: [u32; 3],
    overrides: &BTreeMap<String, f64>,
) -> Result<ComputePipeline, RenderError> {
    let error_scope = gpu.device.push_error_scope(wgpu::ErrorFilter::Validation);
    let module = gpu
        .device
        .create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some(id),
            source: wgpu::ShaderSource::Wgsl(wgsl.into()),
        });
    let pipeline = gpu
        .device
        .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some(id),
            layout: Some(layout),
            module: &module,
            entry_point: Some(entry),
            compilation_options: wgpu::PipelineCompilationOptions {
                constants: &pipeline_constants(overrides),
                ..Default::default()
            },
            cache: None,
        });
    if let Some(error) = pollster::block_on(error_scope.pop()) {
        return Err(RenderError::Backend(format!(
            "compute shader '{id}' is incompatible with the render pipeline: {error}",
        )));
    }
    Ok(ComputePipeline {
        pipeline,
        workgroup_size,
    })
}

pub(crate) fn plugin_raster_pipeline(
    gpu: &GpuContext,
    layout: &wgpu::PipelineLayout,
    id: &str,
    shader: &RasterShader,
    blend: Option<wgpu::BlendState>,
) -> Result<wgpu::RenderPipeline, RenderError> {
    let error_scope = gpu.device.push_error_scope(wgpu::ErrorFilter::Validation);
    let module = gpu
        .device
        .create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some(id),
            source: wgpu::ShaderSource::Wgsl(shader.wgsl().into()),
        });
    let pipeline = raster_pipeline(
        &gpu.device,
        layout,
        &module,
        shader.entries(),
        wgpu::ColorTargetState {
            format: SCENE_FORMAT,
            blend,
            write_mask: wgpu::ColorWrites::ALL,
        },
        id,
        &pipeline_constants(shader.overrides()),
    );
    if let Some(error) = pollster::block_on(error_scope.pop()) {
        return Err(RenderError::Backend(format!(
            "raster shader '{id}' is incompatible with the render pipeline: {error}",
        )));
    }
    Ok(pipeline)
}

pub(crate) struct ItemPipeline {
    pub(crate) inputs: Vec<zerium_shader::ImageRead>,
    pub(crate) pipeline: wgpu::RenderPipeline,
    pub(crate) vertex_count: u32,
}

pub(crate) struct ComputePipeline {
    pub(crate) pipeline: wgpu::ComputePipeline,
    pub(crate) workgroup_size: [u32; 3],
}

pub(crate) fn raster_pipeline<'a>(
    device: &wgpu::Device,
    layout: impl Into<Option<&'a wgpu::PipelineLayout>>,
    module: &wgpu::ShaderModule,
    entries: [&str; 2],
    target: wgpu::ColorTargetState,
    label: &str,
    constants: &[(&str, f64)],
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: layout.into(),
        vertex: wgpu::VertexState {
            module,
            entry_point: Some(entries[0]),
            compilation_options: wgpu::PipelineCompilationOptions {
                constants,
                ..Default::default()
            },
            buffers: &[],
        },
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some(entries[1]),
            compilation_options: wgpu::PipelineCompilationOptions {
                constants,
                ..Default::default()
            },
            targets: &[Some(target)],
        }),
        multiview_mask: None,
        cache: None,
    })
}

//! GPU encoding for independent item, image, and effect-pass nodes.

use zerium_core::plugin::ComputeDispatchDimension;
use zerium_shader::{EffectShaderId, ItemShaderId};

use crate::engine::processing::visual::{
    gpu::{
        SCENE_FORMAT,
        device::{EffectPipeline, RenderDevice, interface::GpuComposite},
    },
    scene::ShaderKind,
};

pub(crate) struct PassBindings<'a> {
    pub(crate) input: &'a wgpu::BindGroup,
    pub(crate) capabilities: &'a wgpu::BindGroup,
}

impl RenderDevice {
    pub(crate) fn encode_item_pass(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target_view: &wgpu::TextureView,
        bindings: PassBindings<'_>,
        shader: &ItemShaderId,
        instance: u32,
    ) {
        let mut pass = render_pass(
            encoder,
            target_view,
            wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
            "zerium-item-pass",
        );
        let pipeline = self
            .item_pipelines
            .get(shader)
            .expect("scene shaders were validated before encoding");
        pass.set_pipeline(&pipeline.pipeline);
        pass.set_bind_group(0, bindings.input, &[]);
        pass.set_bind_group(1, bindings.capabilities, &[]);
        pass.draw(0..pipeline.vertex_count, instance..instance + 1);
    }

    pub(crate) fn encode_frame_pass(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target_view: &wgpu::TextureView,
        bind_group: &wgpu::BindGroup,
        tone_map: bool,
    ) {
        let mut pass = render_pass(
            encoder,
            target_view,
            wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
            "zerium-frame-image-pass",
        );
        pass.set_pipeline(if tone_map {
            &self.hdr_to_sdr_pipeline
        } else {
            &self.frame_pipeline
        });
        pass.set_bind_group(0, bind_group, &[]);
        pass.draw(0..3, 0..1);
    }

    pub(crate) fn encode_composite_pass(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target_view: &wgpu::TextureView,
        source: &wgpu::TextureView,
        info: GpuComposite,
        backdrop: Option<&wgpu::TextureView>,
    ) {
        let buffer = self.gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("zerium-spatial-composite-info"),
            size: size_of::<GpuComposite>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        self.gpu
            .queue
            .write_buffer(&buffer, 0, bytemuck::bytes_of(&info));
        let input = self.composite_input_bind_group(source, &buffer);
        let backdrop = backdrop.map(|view| {
            self.gpu
                .device
                .create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("zerium-blend-backdrop"),
                    layout: &self.layouts.backdrop,
                    entries: &[wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(view),
                    }],
                })
        });
        let mut pass = render_pass(
            encoder,
            target_view,
            wgpu::LoadOp::Load,
            "zerium-effect-composite-pass",
        );

        if let Some(backdrop) = &backdrop {
            pass.set_pipeline(&self.blend_pipeline);
            pass.set_bind_group(1, backdrop, &[]);
        } else {
            pass.set_pipeline(&self.composite_pipeline);
        }

        pass.set_bind_group(0, &input, &[]);
        pass.draw(0..3, 0..1);
    }

    pub(crate) fn encode_output_pass(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target_view: &wgpu::TextureView,
        input: &wgpu::BindGroup,
    ) {
        let mut pass = render_pass(
            encoder,
            target_view,
            wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
            "zerium-output-transform-pass",
        );
        let pipeline = if target_view.texture().format() == SCENE_FORMAT {
            &self.composite_pipeline
        } else {
            &self.output_pipeline
        };
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, input, &[]);
        pass.draw(0..3, 0..1);
    }

    pub(crate) fn encode_effect_pass(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target_view: &wgpu::TextureView,
        bindings: PassBindings<'_>,
        shader: &EffectShaderId,
        kind: ShaderKind,
    ) {
        match (kind, &self.effect_pipelines[shader].pipeline) {
            (ShaderKind::Compute { dispatch }, EffectPipeline::Compute(pipeline)) => {
                let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("zerium-compute-pass"),
                    timestamp_writes: None,
                });
                pass.set_pipeline(&pipeline.pipeline);
                pass.set_bind_group(0, bindings.input, &[]);
                pass.set_bind_group(1, bindings.capabilities, &[]);
                let size = crate::engine::processing::visual::scene::RenderSize::from(target_view);
                let extent = |dimension| match dimension {
                    ComputeDispatchDimension::Width => size.width,
                    ComputeDispatchDimension::Height => size.height,
                    ComputeDispatchDimension::MaxDimension => size.width.max(size.height),
                    ComputeDispatchDimension::One => 1,
                };
                pass.dispatch_workgroups(
                    extent(dispatch[0]).div_ceil(pipeline.workgroup_size[0]),
                    extent(dispatch[1]).div_ceil(pipeline.workgroup_size[1]),
                    extent(dispatch[2]).div_ceil(pipeline.workgroup_size[2]),
                );
            }

            (ShaderKind::Render, EffectPipeline::Raster(pipeline)) => {
                let mut pass = render_pass(
                    encoder,
                    target_view,
                    wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    "zerium-raster-pass",
                );
                pass.set_pipeline(pipeline);
                pass.set_bind_group(0, bindings.input, &[]);
                pass.set_bind_group(1, bindings.capabilities, &[]);
                pass.draw(0..3, 0..1);
            }
            _ => unreachable!("scene pipelines were validated before encoding"),
        }
    }
}

pub(crate) fn render_pass<'a>(
    encoder: &'a mut wgpu::CommandEncoder,
    target: &wgpu::TextureView,
    load: wgpu::LoadOp<wgpu::Color>,
    label: &str,
) -> wgpu::RenderPass<'a> {
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some(label),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: target,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load,
                store: wgpu::StoreOp::Store,
            },
        })],
        ..Default::default()
    })
}

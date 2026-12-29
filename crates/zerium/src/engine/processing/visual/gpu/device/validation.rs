//! Validate scene inputs against the shared device before allocating session resources.
use crate::engine::{
    input::{FrameData, VisualFrame},
    processing::visual::{
        RenderError, RenderScene,
        gpu::device::{EffectPipeline, RenderDevice},
        scene::{FrameInput, InputImage, RenderEffectPass, RenderNodeContent, ShaderKind},
    },
};

impl RenderDevice {
    pub(crate) fn validate_scene(&self, scene: &RenderScene) -> Result<(), RenderError> {
        if scene.size.width == 0 || scene.size.height == 0 {
            return Err(RenderError::Backend(
                "render width and height must both be non-zero".into(),
            ));
        }

        let limits = self.gpu.device.limits();
        // Intermediate extents are validated individually by SurfaceOutput::resolve.
        // The output target is the only unconditional full-frame allocation.
        if scene.size.width > limits.max_texture_dimension_2d
            || scene.size.height > limits.max_texture_dimension_2d
        {
            return Err(RenderError::ResourceLimit(format!(
                "render size {}x{} exceeds GPU limit {}",
                scene.size.width, scene.size.height, limits.max_texture_dimension_2d,
            )));
        }

        let mut item_count = 0_u64;
        for node in &scene.nodes {
            let effect = match &node.content {
                RenderNodeContent::Item(item) => {
                    item_count += 1;
                    if item_count > u64::from(u32::MAX) {
                        return Err(RenderError::Backend(
                            "too many visible items in one frame".into(),
                        ));
                    }
                    if !self.item_pipelines.contains_key(&item.shader) {
                        return Err(RenderError::Backend(format!(
                            "item shader '{}' is not registered",
                            item.shader
                        )));
                    }
                    continue;
                }
                RenderNodeContent::Scene { .. } | RenderNodeContent::View { .. } => continue,
                RenderNodeContent::Effect(effect) => effect,
                RenderNodeContent::Frame(frame) => {
                    if let FrameInput::Ready(frame) = frame {
                        self.frame_extent(frame)?;
                    }
                    continue;
                }
            };
            for pass in effect
                .passes
                .iter()
                .filter_map(RenderEffectPass::shader_pass)
            {
                let program = self
                    .effect_pipelines
                    .get(&pass.shader)
                    .filter(|program| {
                        matches!(
                            (&pass.kind, &program.pipeline),
                            (ShaderKind::Render, EffectPipeline::Raster(_))
                                | (ShaderKind::Compute { .. }, EffectPipeline::Compute(_))
                        )
                    })
                    .ok_or_else(|| {
                        RenderError::Backend(format!(
                            "effect shader '{}' is not registered",
                            pass.shader
                        ))
                    })?;
                let count: usize = program
                    .inputs
                    .iter()
                    .filter(|read| read.access == zerium_shader::ImageAccess::Pixels)
                    .filter_map(|read| effect.inputs.get(read.binding.index()))
                    .map(|input| match &input.value {
                        InputImage::Sequence(samples) => samples.len(),
                        InputImage::Single(_) => 0,
                    })
                    .sum();
                if count > limits.max_texture_array_layers as usize {
                    return Err(RenderError::ResourceLimit(format!(
                        "shader '{}' needs {count} image layers, GPU supports {}",
                        pass.shader, limits.max_texture_array_layers
                    )));
                }
            }
        }

        Ok(())
    }

    /// Validate before either worker upload or scene submission can allocate.
    pub(crate) fn frame_extent(&self, frame: &VisualFrame) -> Result<wgpu::Extent3d, RenderError> {
        frame
            .validate()
            .map_err(|error| RenderError::Backend(error.to_string()))?;
        let limit = self.gpu.device.limits().max_texture_dimension_2d;
        // A small crop can still require full-sized upload textures.
        let [width, height] = match &frame.data {
            FrameData::Video(video) => video.geometry.plane_size,
            FrameData::Rgba(_) => [frame.width, frame.height],
        };
        if width > limit || height > limit {
            return Err(RenderError::ResourceLimit(format!(
                "frame size {width}x{height} exceeds GPU limit {limit}",
            )));
        }
        Ok(wgpu::Extent3d {
            width: frame.width,
            height: frame.height,
            depth_or_array_layers: 1,
        })
    }
}

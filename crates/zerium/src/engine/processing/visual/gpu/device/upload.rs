//! Upload and bind a frame on the device that owns its conversion pipelines.
use std::sync::Arc;

use crate::engine::{
    input::{FrameData, VideoPixels, VisualFrame},
    processing::visual::{
        RenderError,
        gpu::{
            INPUT_FRAME_FORMAT, SCENE_FORMAT,
            device::{
                RenderDevice,
                video::{VideoTarget, YuvUpload},
            },
        },
    },
};

/// Reusing a texture keeps its binding. Only the pixels and source frame change.
pub(crate) struct FrameTexture {
    frame: Arc<VisualFrame>,
    texture: wgpu::Texture,
    binding: wgpu::BindGroup,
}

impl FrameTexture {
    pub(crate) fn frame(&self) -> &Arc<VisualFrame> {
        &self.frame
    }
    pub(crate) fn binding(&self) -> &wgpu::BindGroup {
        &self.binding
    }
}

impl RenderDevice {
    pub(crate) fn update_frame_texture(
        &self,
        uploaded: &mut FrameTexture,
        frame: Arc<VisualFrame>,
        yuv_upload: &mut Option<YuvUpload>,
    ) -> Result<(), RenderError> {
        if uploaded.frame.width != frame.width || uploaded.frame.height != frame.height {
            return Err(RenderError::Backend(
                "cannot reuse a video texture with different dimensions".into(),
            ));
        }
        let extent = self.frame_extent(&frame)?;
        self.write_frame(&uploaded.texture, &frame, extent, yuv_upload)?;
        uploaded.frame = frame;
        Ok(())
    }

    pub(crate) fn upload_frame(
        &self,
        frame: Arc<VisualFrame>,
        yuv_upload: &mut Option<YuvUpload>,
    ) -> Result<Arc<FrameTexture>, RenderError> {
        let texture = self.upload_texture(&frame, yuv_upload)?;
        let view = texture.create_view(&Default::default());
        let binding = self
            .gpu
            .device
            .create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("zerium-frame-image"),
                layout: &self.layouts.frame,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                ],
            });
        Ok(Arc::new(FrameTexture {
            frame,
            texture,
            binding,
        }))
    }

    pub(crate) fn upload_texture(
        &self,
        frame: &VisualFrame,
        yuv_upload: &mut Option<YuvUpload>,
    ) -> Result<wgpu::Texture, RenderError> {
        let extent = self.frame_extent(frame)?;
        let linear_texture = match &frame.data {
            FrameData::Video(video) => video
                .linear_texture(&self.gpu.device)
                .map_err(|e| RenderError::Backend(e.to_string()))?,
            _ => None,
        };
        if let Some(texture) = linear_texture {
            return Ok(texture);
        }
        let texture = self.gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("zerium-video-frame-texture"),
            size: extent,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: if let FrameData::Video(_) = &frame.data {
                SCENE_FORMAT
            } else {
                INPUT_FRAME_FORMAT
            },
            usage: wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        self.write_frame(&texture, frame, extent, yuv_upload)?;
        Ok(texture)
    }

    fn write_frame(
        &self,
        texture: &wgpu::Texture,
        frame: &VisualFrame,
        extent: wgpu::Extent3d,
        yuv_upload: &mut Option<YuvUpload>,
    ) -> Result<(), RenderError> {
        match &frame.data {
            FrameData::Rgba(bytes) => self.gpu.queue.write_texture(
                texture.as_image_copy(),
                bytes,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(frame.width * 4),
                    rows_per_image: Some(extent.height),
                },
                extent,
            ),
            FrameData::Video(video) => {
                let target = VideoTarget {
                    texture,
                    geometry: video.geometry,
                };
                match video
                    .gpu_planes(&self.gpu.device)
                    .map_err(|error| RenderError::Backend(error.to_string()))?
                {
                    Some((planes, format)) => self.video_planes.convert(
                        &self.gpu.device,
                        &self.gpu.queue,
                        planes,
                        format,
                        target,
                    ),
                    None => {
                        let mapped = video
                            .map_cpu_pixels()
                            .map_err(|e| RenderError::Backend(e.to_string()))?;
                        let pixels = mapped
                            .pixels()
                            .map_err(|e| RenderError::Backend(e.to_string()))?;
                        self.write_pixels(target, pixels, yuv_upload);
                    }
                }
                video.store_linear_texture(&self.gpu.device, texture);
            }
        }
        Ok(())
    }

    fn write_pixels(
        &self,
        target: VideoTarget<'_>,
        pixels: VideoPixels<'_>,
        yuv_upload: &mut Option<YuvUpload>,
    ) {
        match pixels {
            VideoPixels::Rgba { plane, color } => {
                self.rgba_upload
                    .convert(&self.gpu.device, &self.gpu.queue, plane, color, target);
            }
            VideoPixels::Yuv { format, planes } => {
                let [width, height] = target.geometry.plane_size;
                let pipeline = &self.yuv_upload;
                if yuv_upload
                    .as_ref()
                    .is_none_or(|upload| !upload.matches(width, height, &format))
                {
                    *yuv_upload =
                        Some(pipeline.create_upload(&self.gpu.device, target.geometry, &format));
                }
                pipeline.convert(
                    &self.gpu.device,
                    &self.gpu.queue,
                    yuv_upload.as_ref().expect("YUV upload exists"),
                    &format,
                    &planes,
                    target,
                );
            }
        }
    }
}

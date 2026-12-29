//! Upload and bind a frame on the device that owns its conversion pipelines.
use std::sync::{Arc, Weak};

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
    // Uploads must not pin decoder buffers or completed CPU rasters.
    frame: Weak<VisualFrame>,
    shared: bool,
    texture: wgpu::Texture,
    binding: wgpu::BindGroup,
}

impl FrameTexture {
    pub(crate) fn matches(&self, frame: &Arc<VisualFrame>) -> bool {
        self.frame.as_ptr() == Arc::as_ptr(frame)
    }

    fn fits(&self, size: wgpu::Extent3d, format: wgpu::TextureFormat) -> bool {
        !self.shared && self.texture.size() == size && self.texture.format() == format
    }

    pub(crate) fn binding(&self) -> &wgpu::BindGroup {
        &self.binding
    }
}

impl RenderDevice {
    pub(crate) fn upload_frame(
        &self,
        frame: &Arc<VisualFrame>,
        sampled: bool,
        available: &mut Vec<FrameTexture>,
        yuv_upload: &mut Option<YuvUpload>,
    ) -> Result<FrameTexture, RenderError> {
        if let Some(index) = available.iter().position(|image| image.matches(frame)) {
            return Ok(available.swap_remove(index));
        }
        // Ordinary video may also be held by the preview scheduler. Its texture
        // belongs to the decoded frame and must never be overwritten by the pool.
        let shared = !sampled && matches!(frame.data, FrameData::Video(_));
        let texture = if shared {
            self.upload_video(frame, yuv_upload)?
        } else {
            let extent = self.frame_extent(frame)?;
            let format = match frame.data {
                FrameData::Rgba(_) => INPUT_FRAME_FORMAT,
                FrameData::Video(_) => SCENE_FORMAT,
            };
            if let Some(index) = available
                .iter()
                .position(|image| image.fits(extent, format))
            {
                let mut image = available.swap_remove(index);
                self.write_frame(&image.texture, frame, extent, yuv_upload)?;
                image.frame = Arc::downgrade(frame);
                return Ok(image);
            }
            let texture = self.frame_texture(extent, format);
            self.write_frame(&texture, frame, extent, yuv_upload)?;
            texture
        };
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
        Ok(FrameTexture {
            frame: Arc::downgrade(frame),
            shared,
            texture,
            binding,
        })
    }

    pub(crate) fn upload_video(
        &self,
        frame: &VisualFrame,
        yuv_upload: &mut Option<YuvUpload>,
    ) -> Result<wgpu::Texture, RenderError> {
        let FrameData::Video(video) = &frame.data else {
            unreachable!("video upload")
        };
        let extent = self.frame_extent(frame)?;
        if let Some(texture) = video.linear_texture(&self.gpu.device)? {
            return Ok(texture);
        }
        let texture = self.frame_texture(extent, SCENE_FORMAT);
        self.write_frame(&texture, frame, extent, yuv_upload)?;
        video.store_linear_texture(&self.gpu.device, &texture);
        Ok(texture)
    }

    fn frame_texture(&self, size: wgpu::Extent3d, format: wgpu::TextureFormat) -> wgpu::Texture {
        self.gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("zerium-frame-texture"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        })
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

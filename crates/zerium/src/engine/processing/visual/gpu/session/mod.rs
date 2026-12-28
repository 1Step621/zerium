//! Mutable resources and submission for one rendering consumer.

use std::sync::{Arc, Mutex};

use wgpu::util::DeviceExt;
use zerium_core::project::BlendMode;
use zerium_shader::{IMAGE_SAMPLER_BINDING, ImageBinding};

use self::cache::{RESOURCE_CACHE_BYTES, ResourceCache, RetainedSurfaces};
use self::resources::{FrameResources, NodeResources, textures::TextureResources};
use crate::engine::{
    GpuContext,
    color::srgb_to_linear,
    input::FrameData,
    processing::visual::{
        gpu::{
            OUTPUT_FORMAT, SCENE_FORMAT,
            device::{
                FrameTexture, PassBindings, RenderDevice,
                interface::{GpuComposite, GpuImage},
                render_pass,
            },
            plan::{
                NodeIdentityCache,
                execution::{
                    ExecutionCommand, ExecutionPlan, PlacedSurface, PlannedSurface,
                    RasterOperation, SurfaceTask,
                },
                surfaces::SurfaceRaster,
            },
        },
        scene::{RenderError, RenderScene, RenderSize, RenderView, SurfaceRect},
    },
};

mod cache;
mod readback;
mod resources;
pub(crate) use self::resources::textures::VideoFrameUploader;

/// A session keeps one output range for the lifetime of its surface cache.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum OutputRange {
    Sdr,
    Hdr,
}

/// Mutable rendering session. Resource pools and uploaded-frame reuse are never
/// shared between concurrent consumers.
pub(crate) struct RenderSession {
    shared: Arc<RenderDevice>,
    output_range: OutputRange,
    state: Mutex<RenderState>,
}

/// Planning and submission share one ordering, including identities and pools.
#[derive(Default)]
struct RenderState {
    frame: Option<FrameResources>,
    node_identities: NodeIdentityCache,
    cache: ResourceCache,
    textures: TextureResources,
}

impl RenderDevice {
    pub(crate) fn create_session(self: &Arc<Self>, output_range: OutputRange) -> RenderSession {
        RenderSession {
            shared: self.clone(),
            output_range,
            state: Mutex::new(RenderState::default()),
        }
    }
}

impl RenderSession {
    pub(crate) fn gpu(&self) -> &GpuContext {
        &self.shared.gpu
    }

    pub(crate) fn fork_for_output(&self, range: OutputRange) -> Self {
        self.shared.create_session(range)
    }
}

/// Only allocated rasters can enter the next frame's cache.
struct RenderedSurface {
    bounds: SurfaceRect,
    rect: SurfaceRect,
    resources: NodeResources,
}

enum LiveSurface {
    Transparent {
        bounds: SurfaceRect,
        view: wgpu::TextureView,
    },
    Rendered(RenderedSurface),
}

/// A consumer sees a borrowed texture with its own placed coordinates.
struct SurfaceView<'a> {
    texture: &'a wgpu::TextureView,
    bounds: SurfaceRect,
    rect: SurfaceRect,
}

impl PlacedSurface {
    fn resolve(self, live: &[Option<LiveSurface>]) -> SurfaceView<'_> {
        let (texture, bounds, rect) = match live[self.id.index()].as_ref().expect("surface is live")
        {
            LiveSurface::Transparent { view, bounds } => (
                view,
                *bounds,
                SurfaceRect {
                    min: [0.; 2],
                    max: [1.; 2],
                },
            ),
            LiveSurface::Rendered(surface) => {
                (&surface.resources.target, surface.bounds, surface.rect)
            }
        };
        SurfaceView {
            texture,
            bounds: bounds.translated(self.offset),
            rect: rect.translated(self.offset),
        }
    }
}

impl SurfaceView<'_> {
    fn size(&self) -> RenderSize {
        self.texture.into()
    }
}

struct SurfaceContext<'a> {
    frame: &'a FrameResources,
    cache: &'a mut ResourceCache,
    frame_images: &'a [Arc<FrameTexture>],
}

impl RenderSession {
    fn take_node_resources(
        &self,
        cache: &mut ResourceCache,
        size: RenderSize,
        uniform_size: u64,
    ) -> NodeResources {
        cache
            .take(size, uniform_size)
            .unwrap_or_else(|| NodeResources::new(&self.shared.gpu.device, size, uniform_size))
    }

    fn local_resources(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        context: &mut SurfaceContext<'_>,
        raster: SurfaceRaster,
        operation: &RasterOperation,
    ) -> NodeResources {
        let size = raster.size();
        let uniform = operation.uniform_bytes();
        let resources = self.take_node_resources(context.cache, size, uniform.len() as u64);
        if !uniform.is_empty() {
            self.write_node_uniform(encoder, resources.uniform(), uniform);
        }
        resources
    }

    fn write_node_uniform(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        destination: &wgpu::Buffer,
        bytes: &[u8],
    ) {
        // Queue::write_buffer runs before the entire submission. A target reused
        // later in this command buffer needs its uniform update at that point.
        let upload = self
            .shared
            .gpu
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("zerium-node-uniform-upload"),
                contents: bytes,
                usage: wgpu::BufferUsages::COPY_SRC,
            });
        encoder.copy_buffer_to_buffer(&upload, 0, destination, 0, bytes.len() as u64);
    }

    fn spatial_composite(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        target_rect: SurfaceRect,
        target_size: RenderSize,
        source: SurfaceView<'_>,
        view: RenderView,
    ) {
        let info = GpuComposite::new(
            source.size(),
            source.rect,
            target_size,
            target_rect,
            view,
            BlendMode::Normal,
        );
        self.shared
            .encode_composite_pass(encoder, target, source.texture, info, None);
    }

    fn composite_layer(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        cache: &mut ResourceCache,
        source: &wgpu::TextureView,
        info: GpuComposite,
    ) {
        let backdrop = (info.blend_mode[0] != BlendMode::Normal as u32).then(|| {
            let backdrop = self.take_node_resources(
                cache,
                RenderSize {
                    width: info.output_size[0],
                    height: info.output_size[1],
                },
                0,
            );
            encoder.copy_texture_to_texture(
                target.texture().as_image_copy(),
                backdrop.target.texture().as_image_copy(),
                wgpu::Extent3d {
                    width: info.output_size[0],
                    height: info.output_size[1],
                    depth_or_array_layers: 1,
                },
            );
            backdrop
        });
        self.shared.encode_composite_pass(
            encoder,
            target,
            source,
            info,
            backdrop.as_ref().map(|resource| &resource.target),
        );
        // All uses are encoded before this allocation can be taken again.
        if let Some(backdrop) = backdrop {
            cache.recycle(backdrop);
        }
    }

    fn render_planned_surface(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        context: &mut SurfaceContext<'_>,
        planned: &PlannedSurface,
        live: &[Option<LiveSurface>],
    ) -> Result<LiveSurface, RenderError> {
        match &planned.task {
            SurfaceTask::Transparent { bounds } => Ok(LiveSurface::Transparent {
                bounds: *bounds,
                view: context.frame.transparent.clone(),
            }),
            SurfaceTask::Cached { key, .. } => context
                .cache
                .take_rendered(*key)
                .map(LiveSurface::Rendered)
                .ok_or_else(|| RenderError::Backend("planned surface cache hit is missing".into())),
            SurfaceTask::NativeFrame { index, bounds } => {
                self.render_native_frame(encoder, context, *index, *bounds)
            }
            SurfaceTask::Raster {
                bounds,
                raster,
                operation,
                ..
            } => Ok(self.encode_raster(encoder, context, *bounds, *raster, operation, live)),
        }
    }

    fn render_native_frame(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        context: &mut SurfaceContext<'_>,
        index: usize,
        bounds: SurfaceRect,
    ) -> Result<LiveSurface, RenderError> {
        let texture = context
            .frame_images
            .get(index)
            .ok_or_else(|| RenderError::Backend("image frame is missing".into()))?;
        let frame = texture.frame();
        let size = RenderSize {
            width: frame.width,
            height: frame.height,
        };
        let resources = self.take_node_resources(context.cache, size, 0);
        // Adapt each HDR source before compositing. The cached upload stays
        // scene-linear and can still supply the original highlights to HDR exports.
        let tone_map = self.output_range == OutputRange::Sdr
            && matches!(&frame.data, FrameData::Video(video) if video.is_hdr());
        self.shared
            .encode_frame_pass(encoder, &resources.target, texture.binding(), tone_map);
        Ok(LiveSurface::Rendered(RenderedSurface {
            bounds,
            rect: bounds,
            resources,
        }))
    }

    fn encode_raster(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        context: &mut SurfaceContext<'_>,
        bounds: SurfaceRect,
        raster: SurfaceRaster,
        operation: &RasterOperation,
        live: &[Option<LiveSurface>],
    ) -> LiveSurface {
        let rect = raster.rect();
        let resources = self.local_resources(encoder, context, raster, operation);
        match operation {
            RasterOperation::Clear => clear_target(encoder, &resources.target),
            RasterOperation::Item {
                shader,
                instance,
                images,
                ..
            } => {
                let bindings = self.image_bind_group(images, live, &context.frame.transparent);
                let item_bindings = self.item_bind_group(context.frame, &resources);
                self.shared.encode_item_pass(
                    encoder,
                    &resources.target,
                    PassBindings {
                        input: &item_bindings,
                        capabilities: &bindings,
                    },
                    shader,
                    *instance,
                );
            }
            RasterOperation::Pass {
                shader,
                kind,
                images,
                ..
            } => {
                let bindings = self.image_bind_group(images, live, &context.frame.transparent);
                let pass_bindings = self.pass_bind_group(context.frame, &resources, *kind);
                self.shared.encode_effect_pass(
                    encoder,
                    &resources.target,
                    PassBindings {
                        input: &pass_bindings,
                        capabilities: &bindings,
                    },
                    shader,
                    *kind,
                );
            }
            RasterOperation::Composite { children } => {
                clear_target(encoder, &resources.target);
                for (blend_mode, child) in children {
                    let surface = child.resolve(live);
                    self.composite_layer(
                        encoder,
                        &resources.target,
                        context.cache,
                        surface.texture,
                        GpuComposite::new(
                            surface.size(),
                            surface.rect,
                            RenderSize::from(&resources.target),
                            rect,
                            RenderView::default(),
                            *blend_mode,
                        ),
                    );
                }
            }
            RasterOperation::View { input, view } => {
                let source = input.resolve(live);
                clear_target(encoder, &resources.target);
                self.spatial_composite(
                    encoder,
                    &resources.target,
                    rect,
                    RenderSize::from(&resources.target),
                    source,
                    *view,
                );
            }
        }
        LiveSurface::Rendered(RenderedSurface {
            bounds,
            rect,
            resources,
        })
    }

    fn image_bind_group(
        &self,
        images: &[(ImageBinding, PlacedSurface)],
        live: &[Option<LiveSurface>],
        fallback: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        let device = &self.shared.gpu.device;
        let image_size = size_of::<GpuImage>();
        let stride = image_size
            .next_multiple_of(device.limits().min_uniform_buffer_offset_alignment as usize);
        let bindings = ImageBinding::all();
        let mut metadata = vec![0_u8; stride * bindings.len()];
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("zerium-image-metadata"),
            size: metadata.len() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut entries = Vec::new();
        for (index, binding) in bindings.into_iter().enumerate() {
            let offset = index * stride;
            let view = if let Some((_, id)) = images.iter().find(|(slot, _)| *slot == binding) {
                let image = id.resolve(live);
                let info = GpuImage::new(image.bounds, image.rect, image.size());
                metadata[offset..offset + image_size].copy_from_slice(bytemuck::bytes_of(&info));
                image.texture
            } else {
                fallback
            };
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
        self.shared.gpu.queue.write_buffer(&buffer, 0, &metadata);
        entries.push(wgpu::BindGroupEntry {
            binding: IMAGE_SAMPLER_BINDING,
            resource: wgpu::BindingResource::Sampler(&self.shared.sampler),
        });
        self.shared
            .gpu
            .device
            .create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("zerium-image-inputs"),
                layout: &self.shared.layouts.capability,
                entries: &entries,
            })
    }

    fn encode_frame(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        resources: &FrameResources,
        frame_images: &[Arc<FrameTexture>],
        execution: &ExecutionPlan,
        cache: &mut ResourceCache,
    ) -> Result<RetainedSurfaces, RenderError> {
        cache.begin_frame(execution);
        let mut surfaces = RetainedSurfaces::new();
        let mut live = (0..execution.surfaces.len())
            .map(|_| None)
            .collect::<Vec<_>>();
        let target_view = &resources.scene;
        let [r, g, b, a] = execution.background;
        let background = wgpu::Color {
            r: srgb_to_linear(r).into(),
            g: srgb_to_linear(g).into(),
            b: srgb_to_linear(b).into(),
            a: a.into(),
        };
        render_pass(
            encoder,
            target_view,
            wgpu::LoadOp::Clear(background),
            "zerium-frame-clear-pass",
        );

        let mut context = SurfaceContext {
            frame: resources,
            cache,
            frame_images,
        };
        for command in &execution.commands {
            match command {
                ExecutionCommand::Render(id) => {
                    live[id.index()] = Some(self.render_planned_surface(
                        encoder,
                        &mut context,
                        &execution.surfaces[id.index()],
                        &live,
                    )?);
                }
                ExecutionCommand::Composite { source, blend_mode } => {
                    let surface = source.resolve(&live);
                    self.composite_layer(
                        encoder,
                        &resources.scene,
                        context.cache,
                        surface.texture,
                        GpuComposite::new(
                            surface.size(),
                            surface.rect,
                            RenderSize::from(&resources.scene),
                            SurfaceRect::viewport(resources.composition_size),
                            RenderView::default(),
                            *blend_mode,
                        ),
                    );
                }
                ExecutionCommand::Release(id) => {
                    let surface = live[id.index()].take().expect("released surface is live");
                    if let LiveSurface::Rendered(surface) = surface {
                        context.cache.recycle(surface.resources);
                    }
                }
                ExecutionCommand::Retain { surface: id, key } => {
                    let surface = live[id.index()].take().expect("retained surface is live");
                    let LiveSurface::Rendered(surface) = surface else {
                        unreachable!("only allocated rasters can be retained");
                    };
                    surfaces.insert(*key, surface);
                }
            }
        }

        Ok(surfaces)
    }

    pub(crate) fn submit_scene(
        &self,
        scene: &RenderScene,
        target_view: &wgpu::TextureView,
    ) -> Result<wgpu::SubmissionIndex, RenderError> {
        self.submit_scene_with(scene, target_view, |_| ())
            .map(|(submission, ())| submission)
    }

    /// Append output work and submit it with the scene before releasing session
    /// resources or publishing cached results for the next frame.
    pub(crate) fn submit_scene_with<T>(
        &self,
        scene: &RenderScene,
        target_view: &wgpu::TextureView,
        encode_output: impl FnOnce(&mut wgpu::CommandEncoder) -> T,
    ) -> Result<(wgpu::SubmissionIndex, T), RenderError> {
        if self.gpu().is_lost() {
            return Err(RenderError::Backend("GPU device was lost".into()));
        }
        if ![OUTPUT_FORMAT, SCENE_FORMAT].contains(&target_view.texture().format()) {
            return Err(RenderError::Backend(
                "Unsupported output surface format".into(),
            ));
        }
        self.shared.validate_scene(scene)?;
        let mut state = self
            .state
            .lock()
            .map_err(|_| RenderError::Backend("render state lock poisoned".into()))?;
        let RenderState {
            frame,
            node_identities,
            cache,
            textures,
        } = &mut *state;
        if frame.take_if(|frame| !frame.matches_scene(scene)).is_some() {
            cache.invalidate_surfaces();
        }
        let execution = ExecutionPlan::build(
            scene,
            node_identities,
            self.shared.gpu.device.limits().max_texture_dimension_2d,
            |key| cache.cached_size(key),
            RESOURCE_CACHE_BYTES,
        )?;
        let frame = match frame {
            Some(frame) => frame,
            None => frame.insert(FrameResources::new(&self.shared, scene, &execution.data)?),
        };
        let frame_images = textures.prepare(&self.shared, &execution.data.frames)?;

        frame.upload(&self.shared, &execution.data)?;

        let mut encoder =
            self.shared
                .gpu
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("zerium-frame-encoder"),
                });
        let surfaces = self.encode_frame(&mut encoder, frame, &frame_images, &execution, cache)?;
        self.shared
            .encode_output_pass(&mut encoder, target_view, &frame.output_input);
        let output = encode_output(&mut encoder);
        let submission = self.shared.gpu.queue.submit([encoder.finish()]);
        drop(frame_images);
        cache.finish_frame(surfaces);
        Ok((submission, output))
    }
}

fn clear_target(encoder: &mut wgpu::CommandEncoder, target: &wgpu::TextureView) {
    render_pass(
        encoder,
        target,
        wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
        "zerium-surface-clear",
    );
}

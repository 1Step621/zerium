//! Mutable resources and submission for one rendering consumer.

use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

use wgpu::util::DeviceExt;
use zerium_core::project::BlendMode;

use self::cache::{RESOURCE_CACHE_BYTES, ResourceCache, RetainedSurfaces};
use self::resources::{
    FrameResources, NodeResources,
    textures::{TextureResources, UploadBatch},
};
use crate::engine::{
    GpuContext,
    color::srgb_to_linear,
    input::{FrameData, MediaError},
    processing::visual::{
        gpu::{
            OUTPUT_FORMAT, SCENE_FORMAT,
            device::{PassBindings, RenderDevice, interface::GpuComposite, render_pass},
            plan::{
                NodeIdentityCache, RenderGraph,
                execution::{
                    ExecutionCommand, ExecutionPlan, PlacedSurface, PlannedSurface,
                    RasterOperation, SurfaceTask,
                },
                surfaces::SurfaceRaster,
            },
        },
        scene::{
            FrameInput, RenderError, RenderScene, RenderSize, RenderView, SampleFrames, SurfaceRect,
        },
    },
};

mod cache;
mod images;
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
    samples: SampleFrames,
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
            LiveSurface::Transparent { view, bounds } => (view, *bounds, SurfaceRect::UNIT),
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
    uploads: UploadBatch<'a>,
    samples: &'a mut SampleFrames,
    cancelled: &'a AtomicBool,
    surface: Option<&'a gpui::WgpuSurfaceHandle>,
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
            SurfaceTask::NativeFrame { frame, bounds } => {
                self.render_native_frame(encoder, context, frame, *bounds)
            }
            SurfaceTask::Raster {
                bounds,
                raster,
                operation,
                ..
            } => self.encode_raster(encoder, context, *bounds, *raster, operation, live),
        }
    }

    fn render_native_frame(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        context: &mut SurfaceContext<'_>,
        input: &FrameInput,
        bounds: SurfaceRect,
    ) -> Result<LiveSurface, RenderError> {
        let frame = context.samples.resolve(input, context.cancelled)?;
        let _guard = context.surface.map(|s| s.submit_guard());
        let texture = context.uploads.prepare(
            &self.shared,
            encoder,
            &frame,
            matches!(input, FrameInput::Sampled { .. }),
        )?;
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
    ) -> Result<LiveSurface, RenderError> {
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
                let bindings = self.image_bind_group(encoder, images, live, context.frame)?;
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
                let bindings = self.image_bind_group(encoder, images, live, context.frame)?;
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
        Ok(LiveSurface::Rendered(RenderedSurface {
            bounds,
            rect,
            resources,
        }))
    }

    fn encode_frame(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        mut context: SurfaceContext<'_>,
        execution: &ExecutionPlan,
    ) -> Result<RetainedSurfaces, RenderError> {
        context.cache.begin_frame(execution);
        let resources = context.frame;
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

        execution.schedule.run(|command| {
            if context.cancelled.load(Ordering::Relaxed) {
                return Err(MediaError::Cancelled.into());
            }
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
                            blend_mode,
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
                    surfaces.insert(key, surface);
                }
            }
            if context
                .uploads
                .account_evictions(context.cache.take_evicted_bytes())
            {
                let _guard = context.surface.map(|s| s.submit_guard());
                context.uploads.flush(&self.shared, encoder)?;
            }
            Ok(())
        })?;

        context.uploads.finish();
        Ok(surfaces)
    }

    /// Append output work to the final batch. Publish retained results only after
    /// the entire scene has been submitted.
    pub(crate) fn submit_scene_with<T>(
        &self,
        scene: &RenderScene,
        target_view: &wgpu::TextureView,
        encode_output: impl FnOnce(&mut wgpu::CommandEncoder) -> T,
    ) -> Result<(wgpu::SubmissionIndex, T), RenderError> {
        if ![OUTPUT_FORMAT, SCENE_FORMAT].contains(&target_view.texture().format()) {
            return Err(RenderError::Backend(
                "Unsupported output surface format".into(),
            ));
        }
        self.render_scene(scene, None, |mut encoder, frame| {
            self.shared
                .encode_output_pass(&mut encoder, target_view, &frame.output_input);
            let output = encode_output(&mut encoder);
            let submission = self.gpu().queue.submit([encoder.finish()]);
            Some((submission, output))
        })
        .map(|result| result.expect("export always submits"))
    }

    /// The background renderer takes the surface lock only around GPU submissions.
    /// Acquire the back buffer after decoding, in case the window was resized.
    pub(crate) fn render_preview(&self, scene: &RenderScene) -> Result<bool, RenderError> {
        let surface = self.gpu().surface.as_ref().expect("preview surface");
        let background = scene.has_samples().then_some(surface);
        // UI paints must never wait behind swapchain reconfiguration.
        let _paint_guard = if background.is_none() {
            let Some(guard) = surface.try_submit_guard() else {
                return Ok(false);
            };
            Some(guard)
        } else {
            None
        };
        self.render_scene(scene, background, |mut encoder, frame| {
            let _guard = background.map(|s| s.submit_guard());
            let (target, size) = surface.back_view_with_size()?;
            if size != (scene.size.width, scene.size.height)
                || scene.cancelled.load(Ordering::Acquire)
            {
                return None;
            }
            self.shared
                .encode_output_pass(&mut encoder, &target, &frame.output_input);
            let submission = self.gpu().queue.submit([encoder.finish()]);
            drop(target);
            surface.present_synced_silent(submission);
            Some(())
        })
        .map(|submitted| submitted.is_some())
    }

    fn render_scene<T>(
        &self,
        scene: &RenderScene,
        surface: Option<&gpui::WgpuSurfaceHandle>,
        submit: impl FnOnce(wgpu::CommandEncoder, &FrameResources) -> Option<T>,
    ) -> Result<Option<T>, RenderError> {
        if self.gpu().is_lost() {
            return Err(RenderError::Backend("GPU device was lost".into()));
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
            samples,
        } = &mut *state;
        if frame.take_if(|frame| !frame.matches_scene(scene)).is_some() {
            cache.invalidate_surfaces();
        }
        let execution = ExecutionPlan::build(
            scene,
            &RenderGraph::build(scene, node_identities, self.shared.as_ref())?,
            self.shared.gpu.device.limits().max_texture_dimension_2d,
            |key| cache.cached_size(key),
            RESOURCE_CACHE_BYTES,
        )?;
        let frame = match frame {
            Some(frame) => frame,
            None => frame.insert(FrameResources::new(&self.shared, scene, &execution.data)?),
        };

        frame.upload(&self.shared, &execution.data)?;

        let mut encoder =
            self.shared
                .gpu
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("zerium-frame-encoder"),
                });
        samples.begin(scene);
        let context = SurfaceContext {
            frame,
            cache,
            uploads: textures.begin(),
            samples,
            cancelled: &scene.cancelled,
            surface,
        };
        let surfaces = self.encode_frame(&mut encoder, context, &execution)?;
        let result = submit(encoder, frame);
        if result.is_some() {
            cache.finish_frame(surfaces);
        }
        Ok(result)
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

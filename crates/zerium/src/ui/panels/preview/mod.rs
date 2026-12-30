use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use ::ui::{
    ContextModal as _,
    slider::{SliderEvent, SliderState},
};
use futures::StreamExt as _;
use gpui::{
    App, Context, Entity, SharedString, Subscription, Task, WgpuSurfaceHandle, Window, prelude::*,
};
use overlays::color_pick;
use rust_i18n::t;
use zerium_core::{
    project::{TimelineEditor, TimelineSnapshot},
    time::{Frame, Time},
};

use self::overlays::editor::PreviewEditorDrag;
use crate::{
    app::{
        preview::{PreviewFrameScheduler, PreviewFrameStatus},
        project::{ProjectSession, ProjectSessionId},
        rendering::RenderRuntime,
        transport::TransportController,
    },
    engine::processing::{
        CalculationPolicy,
        audio::metering::AudioLevelSampler,
        visual::{RenderError, RenderScene, RenderSession, RenderSize},
    },
    ui::{panels::selection::InspectorSelection, workspace::notifications::UiNotifications},
};

mod image;
mod overlays;
mod render;

pub(crate) use self::overlays::color_pick::color_input;

pub(crate) struct PreviewDependencies {
    pub(crate) editor: Entity<TimelineEditor>,
    pub(crate) inspector_selection: Entity<InspectorSelection>,
    pub(crate) transport: Entity<TransportController>,
    pub(crate) session: Entity<ProjectSession>,
    pub(crate) notifications: Entity<UiNotifications>,
    pub(crate) render_runtime: Entity<RenderRuntime>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct RenderedFrame {
    editor_revision: u64,
    frame_revision: u64,
    size: RenderSize,
}

/// The editor is the source of the latest request. Only the request currently
/// waiting for pixels needs its own copy of the timeline.
struct PreviewRequest {
    timeline: TimelineSnapshot,
    time: Time,
    revision: u64,
    size: RenderSize,
}

/// Only one snapshot may be in flight. The editor holds the latest request.
#[derive(Default)]
enum PreviewWork {
    #[default]
    Idle,
    Waiting(PreviewRequest),
    Rendering(PendingFrame),
}

impl PreviewWork {
    fn invalidate(&mut self) {
        match self {
            // Keep the renderer occupied until its completion callback runs.
            Self::Rendering(job) => job.cancelled.store(true, Ordering::Release),
            _ => *self = Self::Idle,
        }
    }

    fn next_request(
        &mut self,
        editor: &TimelineEditor,
        size: RenderSize,
        scheduler: &PreviewFrameScheduler,
        rendered: Option<RenderedFrame>,
    ) -> Option<PreviewRequest> {
        match std::mem::take(self) {
            Self::Rendering(job) => {
                if job.frame.size != size {
                    job.cancelled.store(true, Ordering::Release);
                }
                *self = Self::Rendering(job);
                return None;
            }
            // Finish this snapshot even if edits or playback advanced while waiting.
            Self::Waiting(request) if request.size == size => {
                if scheduler.waiting_for_inputs() {
                    *self = Self::Waiting(request);
                    return None;
                }
                return Some(request);
            }
            Self::Waiting(_) | Self::Idle => {}
        }
        let revision = editor.render_revision();
        if rendered.is_some_and(|frame| frame.editor_revision == revision && frame.size == size)
            && !scheduler.needs_redraw()
        {
            return None;
        }
        Some(PreviewRequest {
            timeline: editor.preview_snapshot(),
            time: editor.playhead_time(),
            revision,
            size,
        })
    }
}

struct PendingFrame {
    frame: RenderedFrame,
    cancelled: Arc<AtomicBool>,
    _task: Task<()>,
}

impl Drop for PendingFrame {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Release);
    }
}

pub(crate) struct Preview {
    editor: Entity<TimelineEditor>,
    inspector_selection: Entity<InspectorSelection>,
    transport: Entity<TransportController>,
    session: Entity<ProjectSession>,
    session_id: ProjectSessionId,
    notifications: Entity<UiNotifications>,
    frame_scheduler: PreviewFrameScheduler,
    audio_level_sampler: AudioLevelSampler,
    seekbar: Entity<SliderState>,
    surface: Option<WgpuSurfaceHandle>,
    render_runtime: Entity<RenderRuntime>,
    error: Option<SharedString>,
    frame_error: Option<SharedString>,
    rendered_frame: Option<RenderedFrame>,
    work: PreviewWork,
    editor_focus: gpui::FocusHandle,
    editor_drag: Option<PreviewEditorDrag>,
    editor_overlay_hidden: bool,
    color_pick: Option<color_pick::ColorPick>,
    image_task: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
    _frame_task: Task<()>,
}

impl Preview {
    const INITIAL_SIZE: RenderSize = RenderSize {
        width: 640,
        height: 360,
    };

    pub(crate) fn new(
        dependencies: PreviewDependencies,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        color_pick::register(window, cx);
        let PreviewDependencies {
            editor,
            inspector_selection,
            transport,
            session,
            notifications,
            render_runtime,
        } = dependencies;
        let session_id = session.read(cx).id();
        let seekbar = cx.new(|_| SliderState::new().min(0.).max(1.).step(0.001));
        let seekbar_subscription = cx.subscribe(&seekbar, |preview, _, event: &SliderEvent, cx| {
            let SliderEvent::Change(value) = event;
            let end = preview.editor.read(cx).end_frame_exclusive().get();
            let frame =
                Frame::new((f64::from(value.end().clamp(0., 1.)) * end as f64).round() as u64);
            preview
                .transport
                .update(cx, |transport, cx| transport.set_playhead(frame, cx));
        });
        let editor_subscription = cx.observe_in(&editor, window, |preview, _, window, cx| {
            preview.sync_seekbar(window, cx);
            cx.notify();
        });
        let inspector_subscription = cx.observe(&inspector_selection, |_, _, cx| cx.notify());
        let transport_subscription = cx.observe(&transport, |_, _, cx| cx.notify());
        let activation_subscription = cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() {
                this.set_fast_forward(false, window, cx);
                this.set_editor_overlay_hidden(false, cx);
                this.cancel_color_pick(window, cx);
            }
        });
        let session_subscription = cx.observe_in(&session, window, |this, _, window, cx| {
            let session_id = this.session.read(cx).id();
            if session_id == this.session_id {
                return;
            }
            this.cancel_color_pick(window, cx);
            this.work.invalidate();
            this.session_id = session_id;
            this.error = None;
            this.frame_error = None;
            this.rendered_frame = None;
            this.editor_drag = None;
            this.audio_level_sampler.clear();
            this.frame_scheduler.reset();
            cx.notify();
        });
        let surface = window.create_wgpu_surface(
            Self::INITIAL_SIZE.width,
            Self::INITIAL_SIZE.height,
            wgpu::TextureFormat::Rgba8UnormSrgb,
        );
        let renderer = surface
            .as_ref()
            .ok_or_else(|| {
                RenderError::Backend("Cannot create a WGPUI GPU surface on this platform".into())
            })
            .and_then(|surface| render_runtime.read(cx).create_preview_session(surface));
        if let Err(error) = &renderer {
            notifications.update(cx, |notifications, cx| {
                notifications.push(
                    t!("preview.initialize_failed", error = error.to_string()).to_string(),
                    cx,
                );
            });
        }
        render_runtime.update(cx, |runtime, _| {
            runtime.set_preview_session(renderer);
        });
        let audio_level_sampler = AudioLevelSampler::default();
        let uploader = render_runtime
            .read(cx)
            .preview_session()
            .map(|renderer| renderer.video_uploader());
        let (frame_scheduler, mut frame_events) = PreviewFrameScheduler::new(uploader);
        let frame_task = cx.spawn(async move |preview, cx| {
            while let Some(event) = frame_events.next().await {
                let Some(preview) = preview.upgrade() else {
                    return;
                };
                preview.update(cx, |preview, cx| {
                    let snapshot = preview.frame_scheduler.handle_event(event);
                    let redraw = preview.frame_scheduler.needs_redraw()
                        || preview.frame_error.as_deref() != snapshot.error.as_deref()
                        || !snapshot.notifications.is_empty();
                    preview.handle_frame_status(&snapshot, cx);
                    if redraw {
                        cx.notify();
                    }
                });
            }
        });

        Self {
            editor,
            inspector_selection,
            transport,
            session,
            session_id,
            notifications,
            frame_scheduler,
            audio_level_sampler,
            seekbar,
            surface,
            render_runtime,
            error: None,
            frame_error: None,
            rendered_frame: None,
            work: PreviewWork::Idle,
            editor_focus: cx.focus_handle(),
            editor_drag: None,
            editor_overlay_hidden: false,
            color_pick: None,
            image_task: None,
            _subscriptions: vec![
                inspector_subscription,
                editor_subscription,
                transport_subscription,
                session_subscription,
                seekbar_subscription,
                activation_subscription,
            ],
            _frame_task: frame_task,
        }
    }

    pub(crate) fn set_editor_overlay_hidden(&mut self, hidden: bool, cx: &mut Context<Self>) {
        if self.editor_overlay_hidden != hidden {
            self.editor_overlay_hidden = hidden;
            cx.notify();
        }
    }

    pub(crate) fn set_fast_forward(
        &mut self,
        enabled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if enabled && !Self::playback_shortcuts_enabled(window, cx) {
            return false;
        }
        self.transport
            .update(cx, |transport, cx| transport.set_fast_forward(enabled, cx))
    }

    fn playback_shortcuts_enabled(window: &mut Window, cx: &mut App) -> bool {
        window.is_window_active()
            && !window.has_active_modal(cx)
            && !window
                .context_stack()
                .iter()
                .any(|context| context.contains("Input"))
    }

    fn seekbar_progress(&self, cx: &App) -> f32 {
        let editor = self.editor.read(cx);
        let end = editor.end_frame_exclusive().get();
        if end == 0 {
            0.
        } else {
            (editor.playhead().get() as f32 / end as f32).clamp(0., 1.)
        }
    }

    fn sync_seekbar(&self, window: &mut Window, cx: &mut Context<Self>) {
        let ratio = self.seekbar_progress(cx);
        if (self.seekbar.read(cx).value().start() - ratio).abs() > f32::EPSILON {
            self.seekbar
                .update(cx, |seekbar, cx| seekbar.set_value(ratio, window, cx));
        }
    }

    /// Keeps the native window alive until GPUI has dropped its WGPU renderer.
    /// GPUI's Wayland window currently stores the native handle before the renderer,
    /// so retaining this handle in the window close callback prevents Vulkan from
    /// destroying its swapchain after the Wayland surface has already been freed.
    pub(crate) fn window_lifetime_guard(&self) -> Option<WgpuSurfaceHandle> {
        self.surface.clone()
    }
}

impl Preview {
    fn recover_gpu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(previous) = self
            .surface
            .as_ref()
            .filter(|surface| surface.is_device_lost())
        else {
            return;
        };
        let (width, height) = previous.size();
        if self.render_runtime.read(cx).preview_session().is_some() {
            log::warn!("Preview GPU was lost; waiting for WGPUI to replace it");
            self.cancel_color_pick(window, cx);
            self.image_task = None;
            self.frame_scheduler.set_uploader(None);
            self.work.invalidate();
            self.render_runtime
                .update(cx, |runtime, _| runtime.clear_preview_session());
            self.rendered_frame = None;
            self.frame_error = None;
        }
        let Some(surface) = window
            .create_wgpu_surface(
                width.max(1),
                height.max(1),
                wgpu::TextureFormat::Rgba8UnormSrgb,
            )
            .filter(|surface| !surface.is_device_lost())
        else {
            return;
        };
        let renderer = self
            .render_runtime
            .read(cx)
            .create_preview_session(&surface);
        if surface.is_device_lost() {
            return;
        }
        match renderer {
            Ok(renderer) => {
                self.frame_scheduler
                    .set_uploader(Some(renderer.video_uploader()));
                self.render_runtime
                    .update(cx, |runtime, _| runtime.set_preview_session(Ok(renderer)));
                self.surface = Some(surface);
                self.error = None;
                log::info!("Preview rebuilt on the replacement GPU device");
            }
            Err(error) => {
                self.surface = Some(surface);
                self.report_error(
                    t!("preview.initialize_failed", error = error.to_string()).to_string(),
                    cx,
                );
            }
        }
    }

    fn prepare_scene(
        &mut self,
        request: &PreviewRequest,
        cx: &mut Context<Self>,
    ) -> Result<(RenderScene, PreviewFrameStatus), RenderError> {
        self.frame_scheduler.begin_frame_demand();
        let playback = &mut self.frame_scheduler;
        let scene = RenderScene::evaluate(
            &request.timeline,
            request.time,
            request.size,
            CalculationPolicy::Fallback,
            |stream, request| Ok::<_, RenderError>(playback.request_frame(stream, request)),
        );
        let snapshot = playback.finish_frame_demand();
        // Reconcile workers and status even when image planning fails. Planning
        // publishes no frame requests until the complete image graph is valid.
        self.handle_frame_status(&snapshot, cx);
        Ok((scene?, snapshot))
    }

    fn handle_frame_status(&mut self, playback: &PreviewFrameStatus, cx: &mut Context<Self>) {
        self.frame_error = playback.error.clone().map(Into::into);
        for message in &playback.notifications {
            self.notifications.update(cx, |notifications, cx| {
                notifications.push(message.clone(), cx);
            });
        }
    }

    fn render_latest_frame(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(surface) = self.surface.clone() else {
            return;
        };
        if surface.is_device_lost() {
            return;
        }
        let (width, height) = surface.size();
        let size = RenderSize { width, height };
        let editor = self.editor.read(cx);
        let Some(request) = self.work.next_request(
            editor,
            size,
            &self.frame_scheduler,
            self.rendered_frame.filter(|_| self.error.is_none()),
        ) else {
            return;
        };
        // The final edit may already have notified us while we were waiting.
        // Ensure it gets a turn even when no more input events follow.
        if request.revision != editor.render_revision() {
            self.request_next_frame(window, cx);
        }
        let (scene, playback) = match self.prepare_scene(&request, cx) {
            Ok(prepared) => prepared,
            Err(error) => {
                self.report_error(
                    t!("preview.build_scene_failed", error = error).to_string(),
                    cx,
                );
                return;
            }
        };
        if self.frame_scheduler.waiting_for_inputs() {
            self.work = PreviewWork::Waiting(request);
            return;
        }
        let Some(renderer) = self.render_runtime.read(cx).preview_session() else {
            return;
        };
        let frame = RenderedFrame {
            editor_revision: request.revision,
            frame_revision: playback.revision,
            size,
        };
        if self.rendered_frame == Some(frame) {
            return;
        }
        if scene.has_samples() {
            self.render_sampled(scene, renderer, frame, cx);
            return;
        }
        let result = renderer.render_preview(&scene);
        // A busy surface can skip submission even after the last edit.
        if matches!(result, Ok(false)) {
            self.request_next_frame(window, cx);
        }
        self.finish_render(frame, result, cx);
    }

    fn finish_render(
        &mut self,
        frame: RenderedFrame,
        result: Result<bool, RenderError>,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(true) => {
                self.rendered_frame = Some(frame);
                self.error = None;
            }
            Ok(false) => {}
            Err(error) => {
                // Don't start a failed background job on every paint.
                self.rendered_frame = Some(frame);
                self.report_error(t!("preview.render_failed", error = error).to_string(), cx);
            }
        }
    }

    fn render_sampled(
        &mut self,
        scene: RenderScene,
        renderer: Arc<RenderSession>,
        frame: RenderedFrame,
        cx: &mut Context<Self>,
    ) {
        let cancelled = scene.cancelled.clone();
        let task = cx.spawn(async move |preview, cx| {
            let result = cx
                .background_spawn(async move { renderer.render_preview(&scene) })
                .await;
            let _ = preview.update(cx, |preview, cx| {
                let PreviewWork::Rendering(job) = std::mem::take(&mut preview.work) else {
                    return;
                };
                if !job.cancelled.load(Ordering::Acquire) {
                    preview.finish_render(job.frame, result, cx);
                }
                cx.notify();
            });
        });
        self.work = PreviewWork::Rendering(PendingFrame {
            frame,
            cancelled,
            _task: task,
        });
    }

    fn report_error(&mut self, message: String, cx: &mut Context<Self>) {
        let message = SharedString::from(message);
        if self.error.as_ref() == Some(&message) {
            return;
        }
        self.error = Some(message.clone());
        self.notifications
            .update(cx, |notifications, cx| notifications.push(message, cx));
    }
}

use gpui::{Bounds, Context, Pixels, Point, Window, point, px};
use zerium_core::{
    project::LayerId,
    time::{Frame, FrameRate, Time},
};

use crate::ui::panels::timeline::{
    LAYER_HEADER_WIDTH, LAYER_HEIGHT, Timeline, TimelineRow, layer_scroll_base,
};

const DEFAULT_VISIBLE_DURATION: Time = Time::new(10.).unwrap();
const MAX_PIXELS_PER_FRAME: f64 = 20.;

#[derive(Clone, Copy, Debug)]
pub(crate) struct TimelineViewport {
    start_time: Time,
    pixels_per_second: f64,
    frame_rate: FrameRate,
    needs_initial_fit: bool,
    followed_playhead: Option<Frame>,
}

impl Default for TimelineViewport {
    fn default() -> Self {
        Self {
            start_time: Time::ZERO,
            pixels_per_second: 1.,
            frame_rate: FrameRate::FPS_30,
            needs_initial_fit: true,
            followed_playhead: None,
        }
    }
}

impl TimelineViewport {
    fn fit_initial(&mut self, width: f32, content_end: Frame, playhead: Frame) -> bool {
        if !self.needs_initial_fit || width <= 0. {
            return false;
        }
        let duration = if content_end.get() > 0 {
            Time::from_frame(content_end, self.frame_rate)
        } else {
            DEFAULT_VISIBLE_DURATION
        };
        self.pixels_per_second = ((width - 32.).max(1.) as f64 / duration.get()).max(f64::EPSILON);
        self.start_time = Time::ZERO;
        self.followed_playhead = Some(playhead);
        self.needs_initial_fit = false;
        true
    }

    pub(crate) fn update_frame_rate(&mut self, frame_rate: FrameRate) {
        self.frame_rate = frame_rate;
    }

    pub(crate) fn frame_rate(self) -> FrameRate {
        self.frame_rate
    }

    pub(crate) fn pixels_per_second(self) -> f64 {
        self.pixels_per_second
    }

    pub(crate) fn pixels_per_frame(self) -> f64 {
        self.pixels_per_second / self.frame_rate.fps()
    }

    pub(crate) fn visible_time_range(self, viewport_width: f32) -> (Time, Time) {
        let start = self.start_time;
        let end = start + self.time_from_pixels(viewport_width.max(1.));
        (start, end)
    }

    pub(crate) fn scroll_horizontal(&mut self, delta_pixels: f32) -> bool {
        let offset = (self.start_time - self.time_from_pixels(delta_pixels)).max(Time::ZERO);
        if offset == self.start_time {
            return false;
        }
        self.start_time = offset;
        true
    }

    pub(crate) fn zoom_horizontal(&mut self, factor: f32, cursor_x: f32) -> bool {
        let old_scale = self.pixels_per_second;
        let scale = (old_scale * factor as f64).clamp(
            f64::EPSILON,
            (MAX_PIXELS_PER_FRAME * self.frame_rate.fps()).max(old_scale),
        );
        if scale == old_scale {
            return false;
        }

        let anchor_time = self.start_time + self.time_from_pixels(cursor_x);
        self.pixels_per_second = scale;
        self.start_time = (anchor_time - self.time_from_pixels(cursor_x)).max(Time::ZERO);
        true
    }

    pub(crate) fn frame_at_x(
        self,
        position_x: f32,
        header_width: f32,
        viewport_width: f32,
    ) -> Frame {
        let viewport_x = (position_x - header_width).clamp(0., viewport_width);
        (self.start_time + self.time_from_pixels(viewport_x)).nearest_frame(self.frame_rate)
    }

    fn time_from_pixels(self, pixels: f32) -> Time {
        Time::new(f64::from(pixels) / self.pixels_per_second).expect("finite timeline coordinates")
    }

    pub(crate) fn x_at_frame(self, frame: Frame) -> f32 {
        self.x_at_time(Time::from_frame(frame, self.frame_rate))
    }

    pub(crate) fn x_at_time(self, time: Time) -> f32 {
        ((time - self.start_time).get() * self.pixels_per_second) as f32
    }

    pub(crate) fn scrub_playhead(&mut self, frame: Frame) {
        // Following a pointer seek changes the time under that same pointer on its next move.
        self.followed_playhead = Some(frame);
    }

    pub(crate) fn follow_playhead(&mut self, frame: Frame, viewport_width: f32) {
        if self.followed_playhead == Some(frame) {
            return;
        }
        self.followed_playhead = Some(frame);
        let playhead_time = Time::from_frame(frame, self.frame_rate);
        let playhead_x = self.x_at_time(playhead_time);
        let margin = 32.;
        if playhead_x >= margin && playhead_x <= viewport_width - margin {
            return;
        }

        let visible_duration = self.time_from_pixels(viewport_width.max(1.));
        self.start_time = (playhead_time - visible_duration / 2.).max(Time::ZERO);
    }
}

impl Timeline {
    pub(crate) fn fit_initial_viewport(&mut self, width: f32, cx: &mut Context<Self>) {
        if !self.viewport.needs_initial_fit {
            return;
        }
        let editor = self.editor.read(cx);
        self.viewport.update_frame_rate(editor.frame_rate());
        let content_end = if editor.active_scene().is_empty() {
            Frame::ZERO
        } else {
            editor.end_frame_exclusive()
        };
        if self
            .viewport
            .fit_initial(width - LAYER_HEADER_WIDTH, content_end, editor.playhead())
        {
            cx.notify();
        }
    }

    pub(crate) fn row_at_position(&self, position: Point<Pixels>) -> Option<TimelineRow<'_>> {
        let scroll = layer_scroll_base(&self.layer_scroll);
        if !scroll.bounds().contains(&position) {
            return None;
        }
        let content_y = f32::from(position.y - scroll.bounds().origin.y - scroll.offset().y);
        Some(
            self.rows
                .row((content_y / LAYER_HEIGHT).floor().max(0.) as usize),
        )
    }

    pub(crate) fn layer_at_content_y(&self, y: f32) -> LayerId {
        self.rows
            .row((y / LAYER_HEIGHT).floor().max(0.) as usize)
            .layer()
    }

    pub(crate) fn track_bounds(&self) -> Bounds<Pixels> {
        let bounds = layer_scroll_base(&self.layer_scroll).bounds();
        Bounds::from_corners(
            bounds.origin + point(px(LAYER_HEADER_WIDTH), px(0.)),
            bounds.bottom_right(),
        )
    }

    pub(crate) fn row_count(&self, window: &Window, cx: &Context<Self>) -> usize {
        let occupied_end = self
            .editor
            .read(cx)
            .last_occupied_layer()
            .map_or(0, |layer| {
                self.rows
                    .layer_row(LayerId::new(layer.get().saturating_add(1)))
            });
        let scroll = layer_scroll_base(&self.layer_scroll);
        let measured_height = f32::from(scroll.bounds().size.height);
        let viewport_height = if measured_height > 0. {
            measured_height
        } else {
            f32::from(window.viewport_size().height)
        };
        let scroll_top = (-f32::from(scroll.offset().y)).max(0.);
        let viewport_end = ((scroll_top + viewport_height) / LAYER_HEIGHT).ceil() as usize;
        occupied_end.max(viewport_end).saturating_add(1)
    }

    pub(crate) fn reset_viewport(&mut self) {
        self.viewport = TimelineViewport::default();
        layer_scroll_base(&self.layer_scroll).set_offset(point(px(0.), px(0.)));
    }

    pub(crate) fn track_viewport_width(&self, window: &Window) -> f32 {
        let measured_width = layer_scroll_base(&self.layer_scroll).bounds().size.width;
        let width = if measured_width > px(0.) {
            measured_width
        } else {
            window.viewport_size().width
        };
        (f32::from(width) - LAYER_HEADER_WIDTH).max(1.)
    }
}

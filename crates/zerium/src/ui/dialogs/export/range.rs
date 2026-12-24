//! The two editable endpoints are inclusive. Convert to a half-open interval once.
use std::ops::Range;

use ::ui::input::InputEvent;
use gpui::{App, Context, Entity, Render, Subscription, Window, div, prelude::*};
use rust_i18n::t;
use zerium_core::time::{Frame, FrameRate, Time};

use super::dialog::format_duration;
use crate::ui::components::{
    form::{form_fields, form_row},
    input::number::{settings::SettingsNumberInput, value::NumericInput},
};

pub(super) struct RangeInput {
    start: Entity<SettingsNumberInput>,
    last: Entity<SettingsNumberInput>,
    limit: Frame,
    rate: FrameRate,
    _subscriptions: [Subscription; 2],
}

impl RangeInput {
    pub(super) fn new(
        frames: Range<Frame>,
        limit: Frame,
        rate: FrameRate,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut endpoint = |frame: Frame| {
            let field = cx.new(|cx| {
                SettingsNumberInput::new(frame.to_string(), NumericInput::U32, 1., "f", window, cx)
                    .with_bounds(0., (limit - Frame::ONE).get() as f64)
            });
            let input = field.read(cx).input();
            let subscription = cx.subscribe(&input, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            });
            (field, subscription)
        };
        let (start, start_subscription) = endpoint(frames.start);
        let (last, last_subscription) = endpoint(frames.end - Frame::ONE);
        Self {
            start,
            last,
            limit,
            rate,
            _subscriptions: [start_subscription, last_subscription],
        }
    }

    pub(super) fn value(&self, cx: &App) -> Result<Range<Frame>, String> {
        let frame = |input: &Entity<SettingsNumberInput>| {
            input
                .read(cx)
                .value(cx)
                .trim()
                .parse::<u64>()
                .ok()
                .map(Frame::new)
        };
        if let Some((start, last)) = frame(&self.start).zip(frame(&self.last))
            && start <= last
            && last < self.limit
        {
            return Ok(start..last + Frame::ONE);
        }
        Err(t!("export.invalid_range", max = self.limit - Frame::ONE).to_string())
    }
}

impl Render for RangeInput {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let length = self
            .value(cx)
            .map(|frames| {
                let count = frames.end - frames.start;
                let duration = format_duration(Time::from_frame(count, self.rate));
                format!("{duration}  ({count} f)")
            })
            .unwrap_or_else(|_| "—".into());
        form_fields()
            .gap_1()
            .child(form_row(
                t!("export.frame_range").to_string(),
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().min_w_0().flex_1().child(self.start.clone()))
                    .child("–")
                    .child(div().min_w_0().flex_1().child(self.last.clone())),
            ))
            .child(form_row(t!("export.range_duration").to_string(), length).min_h_0())
    }
}

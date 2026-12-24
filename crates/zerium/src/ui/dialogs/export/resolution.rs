//! Linked dimensions and aspect-preserving presets for one export.
use ::ui::{
    button::Button,
    input::{InputEvent, InputState},
};
use gpui::{App, Context, Entity, Render, Subscription, Window, div, prelude::*};
use rust_i18n::t;
use zerium_core::project::{ExportSettings, ExportSettingsError, ProjectResolution};

use crate::ui::components::input::{
    choice::choice_menu,
    number::{settings::SettingsNumberInput, value::NumericInput},
    set_input_text,
};

pub(super) struct ResolutionInput {
    width: Entity<SettingsNumberInput>,
    height: Entity<SettingsNumberInput>,
    presets: Vec<(ProjectResolution, String)>,
    _subscriptions: [Subscription; 2],
}

impl ResolutionInput {
    pub(super) fn new(
        project: ProjectResolution,
        settings: &ExportSettings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let alignment = settings.container.dimension_alignment();
        let w = project.width();
        let h = project.height();
        let mut field = |axis: u32| {
            // Round the upper bound down so that scaling the longer edge cannot
            // exceed the renderer's limit.
            let limit = ProjectResolution::MAX_DIMENSION * axis / w.max(h);
            let max = (limit / alignment).max(1) * alignment;
            cx.new(|cx| {
                SettingsNumberInput::new(
                    axis.next_multiple_of(alignment).to_string(),
                    NumericInput::U32,
                    f64::from(alignment),
                    "",
                    window,
                    cx,
                )
                .with_bounds(f64::from(alignment), f64::from(max))
            })
        };
        let width = field(w);
        let height = field(h);
        // Always scale from the original canvas, so editing alternate axes
        // never accumulates rounding errors.
        let width_input = width.read(cx).input();
        let height_input = height.read(cx).input();
        let mut link = |source: &Entity<InputState>, other: &Entity<InputState>, from, to| {
            let other = other.clone();
            cx.subscribe_in(
                source,
                window,
                move |_, input, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::Change) {
                        let text = dimension(&input.read(cx).value())
                            .map(|value| scaled(value, from, to, alignment).to_string())
                            .unwrap_or_default();
                        set_input_text(&other, text, window, cx);
                        cx.notify();
                    }
                },
            )
        };
        let subscriptions = [
            link(&width_input, &height_input, w, h),
            link(&height_input, &width_input, h, w),
        ];
        Self {
            width,
            height,
            presets: resolution_presets(project, settings),
            _subscriptions: subscriptions,
        }
    }

    fn resolution(&self, cx: &App) -> Option<ProjectResolution> {
        ProjectResolution::new(
            dimension(&self.width.read(cx).value(cx))?,
            dimension(&self.height.read(cx).value(cx))?,
        )
    }

    pub(super) fn value(
        &self,
        settings: &ExportSettings,
        cx: &App,
    ) -> Result<ProjectResolution, String> {
        let size = self.resolution(cx).ok_or_else(|| {
            t!(
                "project.invalid_resolution",
                max = ProjectResolution::MAX_DIMENSION
            )
            .to_string()
        })?;
        settings
            .validate_resolution(size)
            .map_err(|error| match error {
                ExportSettingsError::UnevenDimensions => t!("export.even_dimensions").to_string(),
                _ => error.to_string(),
            })?;
        Ok(size)
    }
}

impl Render for ResolutionInput {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .w_full()
            .flex()
            .gap_1()
            .items_center()
            .child(div().flex_1().min_w_0().child(self.width.clone()))
            .child("×")
            .child(div().flex_1().min_w_0().child(self.height.clone()))
            .when(!self.presets.is_empty(), |row| {
                row.child(choice_menu(
                    Button::new("export-resolution-presets")
                        .outline()
                        .label(t!("export.presets").to_string()),
                    self.resolution(cx),
                    self.presets.iter().cloned(),
                    cx.listener(|this, size: &ProjectResolution, window, cx| {
                        for (field, value) in
                            [(&this.width, size.width()), (&this.height, size.height())]
                        {
                            set_input_text(&field.read(cx).input(), value.to_string(), window, cx);
                        }
                        cx.notify();
                    }),
                ))
            })
    }
}

fn resolution_presets(
    project: ProjectResolution,
    settings: &ExportSettings,
) -> Vec<(ProjectResolution, String)> {
    let alignment = settings.container.dimension_alignment();
    let (w, h) = (project.width(), project.height());
    let mut presets = Vec::new();
    if settings.validate_resolution(project).is_ok() {
        presets.push((
            project,
            t!("export.project_size", width = w, height = h).to_string(),
        ));
    }
    // Use the short edge for both portrait and landscape compositions.
    for short in [360, 480, 720, 1080, 1440, 2160, 4320] {
        let long = scaled(short, w.min(h), w.max(h), alignment);
        let (width, height) = if w >= h { (long, short) } else { (short, long) };
        if let Some(size) = ProjectResolution::new(width, height)
            && size != project
            && settings.validate_resolution(size).is_ok()
        {
            presets.push((size, format!("{width} × {height}")));
        }
    }
    presets
}

fn dimension(text: &str) -> Option<u32> {
    text.trim()
        .parse()
        .ok()
        .filter(|value| (1..=ProjectResolution::MAX_DIMENSION).contains(value))
}

/// Round once to the closest representable pixel count on the other axis.
fn scaled(value: u32, from: u32, to: u32, alignment: u32) -> u32 {
    let unit = from * alignment;
    ((value * to + unit / 2) / unit).max(1) * alignment
}

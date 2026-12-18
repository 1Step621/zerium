use gpui::{App, AppContext as _, Entity, Window};
use rust_i18n::t;
use zerium_core::{
    project::{BeatGuide, ProjectResolution},
    time::{FrameRate, Time},
};

use crate::ui::components::input::number::{
    settings::SettingsNumberInput,
    value::NumericInput::{F32, U32},
};

#[derive(Clone)]
pub(crate) struct ProjectSettingsInputs {
    pub(crate) width: Entity<SettingsNumberInput>,
    pub(crate) height: Entity<SettingsNumberInput>,
    pub(crate) frame_rate_numerator: Entity<SettingsNumberInput>,
    pub(crate) frame_rate_denominator: Entity<SettingsNumberInput>,
    pub(crate) bpm: Entity<SettingsNumberInput>,
    pub(crate) beat_offset: Entity<SettingsNumberInput>,
}

impl ProjectSettingsInputs {
    pub(crate) fn new(
        resolution: ProjectResolution,
        frame_rate: FrameRate,
        beat_guide: BeatGuide,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        let mut number_input = |value: String, number, step, suffix| {
            cx.new(|cx| {
                SettingsNumberInput::new(
                    value,
                    number,
                    step,
                    suffix,
                    Some((
                        t!("hints.drag").to_string().into(),
                        t!("hints.fine_adjustment").to_string().into(),
                    )),
                    window,
                    cx,
                )
            })
        };
        Self {
            width: number_input(resolution.width().to_string(), U32, 1., ""),
            height: number_input(resolution.height().to_string(), U32, 1., ""),
            frame_rate_numerator: number_input(frame_rate.numerator().to_string(), U32, 1., ""),
            frame_rate_denominator: number_input(frame_rate.denominator().to_string(), U32, 1., ""),
            bpm: number_input(beat_guide.bpm().to_string(), F32, 1., ""),
            beat_offset: number_input(beat_guide.offset().get().to_string(), F32, 0.01, "s"),
        }
    }

    pub(crate) fn values(
        &self,
        cx: &App,
    ) -> Result<(ProjectResolution, FrameRate, BeatGuide), String> {
        let Self {
            width,
            height,
            frame_rate_numerator: numerator,
            frame_rate_denominator: denominator,
            bpm,
            beat_offset,
        } = self;
        let resolution = width
            .read(cx)
            .value(cx)
            .trim()
            .parse::<u32>()
            .ok()
            .zip(height.read(cx).value(cx).trim().parse::<u32>().ok())
            .and_then(|(width, height)| ProjectResolution::new(width, height))
            .ok_or_else(|| {
                t!(
                    "project.invalid_resolution",
                    max = ProjectResolution::MAX_DIMENSION
                )
                .to_string()
            })?;
        let numerator = numerator
            .read(cx)
            .value(cx)
            .trim()
            .parse::<u32>()
            .map_err(|_| t!("project.invalid_integer_frame_rate").to_string())?;
        let denominator = denominator
            .read(cx)
            .value(cx)
            .trim()
            .parse::<u32>()
            .map_err(|_| t!("project.invalid_integer_frame_rate").to_string())?;
        let frame_rate = FrameRate::new(numerator, denominator)
            .ok_or_else(|| t!("project.invalid_frame_rate").to_string())?;
        let offset_seconds = beat_offset
            .read(cx)
            .value(cx)
            .trim()
            .parse::<f32>()
            .ok()
            .and_then(|value| Time::new(f64::from(value)))
            .ok_or_else(|| t!("project.invalid_beat_offset").to_string())?;
        let beat_guide = bpm
            .read(cx)
            .value(cx)
            .trim()
            .parse::<f32>()
            .ok()
            .and_then(|bpm| BeatGuide::new(bpm, offset_seconds))
            .ok_or_else(|| t!("project.invalid_bpm").to_string())?;
        Ok((resolution, frame_rate, beat_guide))
    }
}

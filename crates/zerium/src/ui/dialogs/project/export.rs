use ::ui::{Selectable as _, Sizable as _, button::Button, switch::Switch};
use gpui::{App, Context, Entity, Render, Window, div, prelude::*};
use rust_i18n::t;
use zerium_core::project::{
    AudioCodec, ExportBitDepth, ExportColorRange, ExportColorSpace, ExportContainer,
    ExportSettings, VideoCodec,
};

use crate::ui::components::{
    form::{form_fields, form_row},
    input::{
        choice::choice_menu,
        number::{settings::SettingsNumberInput, value::NumericInput},
    },
};

/// A dialog draft. The project is updated only when the user confirms it.
pub(crate) struct ExportSettingsForm {
    draft: ExportSettings,
    video_bitrate_input: Entity<SettingsNumberInput>,
    audio_bitrate_input: Entity<SettingsNumberInput>,
}

impl ExportSettingsForm {
    pub(crate) fn new(
        settings: ExportSettings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut bitrate_input = |value: u32| {
            cx.new(|cx| {
                SettingsNumberInput::new(
                    value.to_string(),
                    NumericInput::U32,
                    1.,
                    "kbps",
                    Some((
                        rust_i18n::t!("hints.drag").to_string().into(),
                        rust_i18n::t!("hints.fine_adjustment").to_string().into(),
                    )),
                    window,
                    cx,
                )
            })
        };
        let video_bitrate_input = bitrate_input(settings.video_bitrate_kbps.unwrap_or(10_000));
        let audio_bitrate_input = bitrate_input(settings.audio_bitrate_kbps);
        Self {
            draft: settings,
            video_bitrate_input,
            audio_bitrate_input,
        }
    }

    pub(crate) fn settings(&self, cx: &App) -> Result<ExportSettings, String> {
        let mut settings = self.draft.clone();
        let number = |input: &Entity<SettingsNumberInput>| {
            input
                .read(cx)
                .value(cx)
                .trim()
                .parse::<u32>()
                .map_err(|_| t!("export.invalid_number").to_string())
        };
        if settings.container != ExportContainer::Gif && settings.video_bitrate_kbps.is_some() {
            settings.video_bitrate_kbps = Some(number(&self.video_bitrate_input)?);
        }
        if settings.exports_audio() && settings.audio_codec != AudioCodec::Flac {
            settings.audio_bitrate_kbps = number(&self.audio_bitrate_input)?;
        }
        settings.validate().map_err(|error| error.to_string())?;
        Ok(settings)
    }
}

impl Render for ExportSettingsForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let color = self.draft.color;
        let container = self.draft.container;
        let video_codec = self.draft.video_codec;
        let audio_codec = self.draft.audio_codec;
        form_fields()
            .child(form_row(
                t!("export.format").to_string(),
                choice_menu(
                    Button::new("export-container")
                        .outline()
                        .label(container.to_string()),
                    Some(container),
                    ExportContainer::ALL
                        .iter()
                        .map(|choice| (*choice, choice.to_string())),
                    cx.listener(|this, container: &ExportContainer, _, cx| {
                        this.draft.set_container(*container);
                        cx.notify();
                    }),
                ),
            ))
            .when(container == ExportContainer::Gif, |form| {
                form.child(form_row(
                    t!("export.loop").to_string(),
                    Switch::new("export-gif-loop")
                        .small()
                        .checked(self.draft.gif_loop)
                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                            this.draft.gif_loop = *checked;
                            cx.notify();
                        })),
                ))
            })
            .when(container != ExportContainer::Gif, |form| {
                form.child(form_row(
                    t!("export.video_codec").to_string(),
                    choice_menu(
                        Button::new("export-video-codec")
                            .outline()
                            .label(video_codec.to_string()),
                        Some(video_codec),
                        container
                            .video_codecs()
                            .iter()
                            .map(|choice| (*choice, choice.to_string())),
                        cx.listener(|this, codec: &VideoCodec, _, cx| {
                            this.draft.video_codec = *codec;
                            cx.notify();
                        }),
                    ),
                ))
                .child(form_row(
                    t!("export.color_space").to_string(),
                    choice_menu(
                        Button::new("export-color-space")
                            .outline()
                            .label(color.space.to_string()),
                        Some(color.space),
                        ExportColorSpace::ALL
                            .iter()
                            .map(|choice| (*choice, choice.to_string())),
                        cx.listener(|this, space: &ExportColorSpace, _, cx| {
                            this.draft.color.set_space(*space);
                            cx.notify();
                        }),
                    ),
                ))
                .child(form_row(
                    t!("export.bit_depth").to_string(),
                    div().flex().gap_1().children(
                        [ExportBitDepth::Eight, ExportBitDepth::Ten]
                            .into_iter()
                            .enumerate()
                            .map(|(index, depth)| {
                                Button::new(("export-bit-depth", index))
                                    .small()
                                    .outline()
                                    .label(depth.to_string())
                                    .selected(color.depth == depth)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.draft.color.set_depth(depth);
                                        cx.notify();
                                    }))
                            }),
                    ),
                ))
                .child(form_row(
                    t!("export.color_range").to_string(),
                    div().flex().gap_1().children(
                        [
                            (ExportColorRange::Limited, t!("export.range_limited")),
                            (ExportColorRange::Full, t!("export.range_full")),
                        ]
                        .into_iter()
                        .enumerate()
                        .map(|(index, (range, label))| {
                            Button::new(("export-color-range", index))
                                .small()
                                .outline()
                                .label(label.to_string())
                                .selected(color.range == range)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.draft.color.range = range;
                                    cx.notify();
                                }))
                        }),
                    ),
                ))
                .child(form_row(
                    t!("export.video_bitrate").to_string(),
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            Switch::new("export-custom-bitrate")
                                .small()
                                .checked(self.draft.video_bitrate_kbps.is_some())
                                .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                    this.draft.video_bitrate_kbps = checked.then_some(10_000);
                                    cx.notify();
                                })),
                        )
                        .when(self.draft.video_bitrate_kbps.is_some(), |row| {
                            row.child(self.video_bitrate_input.clone())
                        })
                        .when(self.draft.video_bitrate_kbps.is_none(), |row| {
                            row.child(t!("export.automatic").to_string())
                        }),
                ))
                .child(form_row(
                    t!("export.audio").to_string(),
                    Switch::new("export-audio")
                        .small()
                        .checked(self.draft.audio_enabled)
                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                            this.draft.audio_enabled = *checked;
                            cx.notify();
                        })),
                ))
            })
            .when(self.draft.exports_audio(), |form| {
                form.child(form_row(
                    t!("export.audio_codec").to_string(),
                    choice_menu(
                        Button::new("export-audio-codec")
                            .outline()
                            .label(audio_codec.to_string()),
                        Some(audio_codec),
                        container
                            .audio_codecs()
                            .iter()
                            .map(|choice| (*choice, choice.to_string())),
                        cx.listener(|this, codec: &AudioCodec, _, cx| {
                            this.draft.set_audio_codec(*codec);
                            cx.notify();
                        }),
                    ),
                ))
                .child(form_row(
                    t!("export.sample_rate").to_string(),
                    div()
                        .flex()
                        .gap_1()
                        .children(audio_codec.sample_rates().iter().copied().map(|rate| {
                            Button::new(("export-sample-rate", rate as usize))
                                .small()
                                .outline()
                                .label(format!("{} kHz", rate as f32 / 1000.))
                                .selected(self.draft.audio_sample_rate == rate)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.draft.audio_sample_rate = rate;
                                    cx.notify();
                                }))
                        })),
                ))
                .child(form_row(
                    t!("export.channels").to_string(),
                    div().flex().gap_1().children(
                        [
                            (1, t!("export.mono").to_string()),
                            (2, t!("export.stereo").to_string()),
                        ]
                        .into_iter()
                        .map(|(channels, label)| {
                            Button::new(("export-channels", channels as usize))
                                .small()
                                .outline()
                                .label(label)
                                .selected(self.draft.audio_channels == channels)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.draft.audio_channels = channels;
                                    cx.notify();
                                }))
                        }),
                    ),
                ))
                .when(audio_codec != AudioCodec::Flac, |form| {
                    form.child(form_row(
                        t!("export.audio_bitrate").to_string(),
                        self.audio_bitrate_input.clone(),
                    ))
                })
            })
    }
}

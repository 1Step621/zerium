use std::{
    ops::Range,
    path::{Path, PathBuf},
};

use ::ui::{
    ContextModal as _, Disableable as _, IconName, Sizable as _, StyledExt as _,
    button::Button,
    modal::{Modal, ModalButtonProps},
};
use gpui::{App, Context, Entity, Window, div, prelude::*};
use rust_i18n::t;
use zerium_core::{
    project::{AudioCodec, ExportColorRange, ExportContainer, ExportSettings},
    time::{Frame, Time},
};

use super::{ExportDialog, range::RangeInput, resolution::ResolutionInput};
use crate::{
    app::{
        export::ExportTarget,
        project::{ProjectActivity, ProjectSessionEntityExt as _, TimelineEditorEntityExt as _},
    },
    ui::components::form::{form_dialog, form_fields, form_row},
};

#[derive(Clone)]
struct ExportDraft {
    destination: Entity<PathBuf>,
    resolution: Entity<ResolutionInput>,
    range: Option<Entity<RangeInput>>,
}

impl ExportDraft {
    fn target(
        &self,
        settings: &ExportSettings,
        end: Frame,
        cx: &App,
    ) -> Result<ExportTarget, String> {
        Ok(ExportTarget {
            path: self.destination.read(cx).clone(),
            resolution: self.resolution.read(cx).value(settings, cx)?,
            frames: match &self.range {
                Some(input) => input.read(cx).value(cx)?,
                None => Frame::ZERO..end,
            },
        })
    }
}

impl ExportDialog {
    pub(crate) fn open_dialog(
        &mut self,
        selected: Option<Range<Frame>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.destination_task.is_some() || self.export.read(cx).progress().is_some() {
            return;
        }
        let editor = self.editor.read(cx);
        let frame_rate = editor.frame_rate();
        let resolution = editor.resolution();
        let frame_count = editor.snapshot().end_frame_exclusive();
        let duration_label = format_duration(Time::from_frame(frame_count, frame_rate));
        let frame_rate_label = format!("{:.2} fps", frame_rate.fps());
        let settings = editor.export_settings().clone();
        let output = self.output_path(cx);
        let draft = ExportDraft {
            destination: cx.new(|_| output),
            resolution: cx.new(|cx| ResolutionInput::new(resolution, &settings, window, cx)),
            range: selected.map(|frames| {
                cx.new(|cx| RangeInput::new(frames, frame_count, frame_rate, window, cx))
            }),
        };
        let format_label = if settings.container == ExportContainer::Gif {
            settings.container.to_string()
        } else {
            format!("{} / {}", settings.container, settings.video_codec)
        };
        let format_details = export_details(&settings);
        let controller = cx.entity();
        let session_id = self.session.read(cx).id();
        window.open_modal(cx, move |modal: Modal, window, cx| {
            let export = controller.read(cx);
            let output = draft.destination.read(cx).display().to_string();
            let busy =
                export.destination_task.is_some() || export.export.read(cx).progress().is_some();
            let destination_controller = controller.clone();
            let confirm_controller = controller.clone();
            let confirm = draft.clone();
            let destination_draft = draft.destination.clone();
            form_dialog(
                modal,
                if draft.range.is_some() {
                    t!("export.range_title")
                } else {
                    t!("export.title")
                }
                .to_string(),
                crate::ui::theme::FONT_FAMILY,
                window,
            )
            .width(gpui::px(560.))
            .button_props(
                ModalButtonProps::default()
                    .ok_text(t!("export.start").to_string())
                    .cancel_text(t!("common.cancel").to_string()),
            )
            .on_ok(move |_, window, cx| {
                confirm_controller.update(cx, |controller, cx| {
                    if controller.destination_task.is_some()
                        || controller.export.read(cx).progress().is_some()
                    {
                        return false;
                    }
                    if !controller.session.read(cx).is_current(session_id) {
                        return false;
                    }
                    let settings = controller.editor.read(cx).export_settings();
                    let target = match confirm.target(settings, frame_count, cx) {
                        Ok(target) => target,
                        Err(error) => {
                            controller.notifications.update(cx, |notifications, cx| {
                                notifications.push(error, cx);
                            });
                            return false;
                        }
                    };
                    controller.request_export(target, window, cx)
                })
            })
            .child(
                form_fields()
                    .gap_1()
                    .child(form_row(
                        t!("export.destination").to_string(),
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(div().min_w_0().flex_1().truncate().child(output.clone()))
                            .child(
                                Button::new("export-destination")
                                    .small()
                                    .icon(IconName::Folder)
                                    .tooltip(format!(
                                        "{}\n{output}",
                                        t!("export.choose_destination")
                                    ))
                                    .disabled(busy)
                                    .on_click(move |_, _, cx| {
                                        destination_controller.update(cx, |controller, cx| {
                                            if controller.session.read(cx).is_current(session_id) {
                                                controller
                                                    .choose_output(destination_draft.clone(), cx);
                                            }
                                        });
                                    }),
                            ),
                    ))
                    .child(
                        form_row(t!("export.format").to_string(), format_label.clone()).min_h_0(),
                    )
                    .child(form_row(
                        t!("export.resolution").to_string(),
                        draft.resolution.clone(),
                    ))
                    .child(
                        form_row(
                            t!("export.frame_rate").to_string(),
                            frame_rate_label.clone(),
                        )
                        .min_h_0(),
                    )
                    .child(match &draft.range {
                        Some(input) => input.clone().into_any_element(),
                        None => form_row(t!("export.duration").to_string(), duration_label.clone())
                            .min_h_0()
                            .into_any_element(),
                    })
                    .children(
                        format_details
                            .iter()
                            .cloned()
                            .map(|(label, value)| form_row(label, value).min_h_0()),
                    ),
            )
        });
    }

    fn output_path(&self, cx: &App) -> PathBuf {
        let settings = self.editor.read(cx).export_settings();
        let extension = settings.container.extension();
        if let Some(output) = &settings.destination {
            return output.with_extension(extension);
        }
        if let Some(path) = self.session.read(cx).path() {
            return path.with_extension(extension);
        }
        let initial_directory = directories::UserDirs::new()
            .map(|directories| {
                directories
                    .video_dir()
                    .unwrap_or(directories.home_dir())
                    .to_path_buf()
            })
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from("."));
        initial_directory.join("output").with_extension(extension)
    }

    fn choose_output(&mut self, destination: Entity<PathBuf>, cx: &mut Context<Self>) {
        if self.destination_task.is_some() || self.export.read(cx).progress().is_some() {
            return;
        }
        let output = destination.read(cx).clone();
        let extension = self.editor.read(cx).export_settings().container.extension();
        let receiver = cx.prompt_for_new_path(
            output.parent().unwrap_or(Path::new(".")),
            output.file_name().and_then(|name| name.to_str()),
        );
        let operation = self
            .session
            .begin_operation(cx, ProjectActivity::SelectFile);
        let task = cx.spawn(async move |controller, cx| {
            let result = receiver
                .await
                .map_err(|error| t!("export.destination_picker_failed", error = error).to_string())
                .and_then(|result| {
                    result.map_err(|error| {
                        t!("export.select_destination_failed", error = error).to_string()
                    })
                });
            let _ = controller.update(cx, |controller, cx| {
                if !controller.session.finish_operation(cx, operation) {
                    return;
                }
                controller.destination_task = None;
                match result {
                    Ok(Some(mut output)) => {
                        output.set_extension(extension);
                        destination.update(cx, |destination, cx| {
                            *destination = output;
                            cx.notify();
                        });
                    }
                    Ok(None) => {}
                    Err(error) => controller.notifications.update(cx, |notifications, cx| {
                        notifications.push(error, cx);
                    }),
                }
                cx.notify();
            });
        });
        self.destination_task = Some(task);
        cx.notify();
    }

    fn start_export(&self, target: ExportTarget, cx: &mut Context<Self>) -> bool {
        if let Err(error) = self.editor.try_update_if_changed(cx, |editor| {
            editor.update_export_destination(target.path.clone())
        }) {
            self.notifications.update(cx, |notifications, cx| {
                notifications.push(error.to_string(), cx);
            });
            return false;
        }
        self.export
            .update(cx, |export, cx| export.start_export(target, cx));
        true
    }

    fn request_export(
        &self,
        target: ExportTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !target.path.exists() {
            return self.start_export(target, cx);
        }
        let controller = cx.entity();
        let session_id = self.session.read(cx).id();
        // Open after the export settings modal closes.
        window.defer(cx, move |window, cx| {
            window.open_modal(cx, move |modal: Modal, _, _| {
                let controller = controller.clone();
                let confirmed = target.clone();
                modal
                    .title(
                        div()
                            .font_family(crate::ui::theme::FONT_FAMILY)
                            .font_normal()
                            .child(t!("export.overwrite_title").to_string()),
                    )
                    .confirm()
                    .button_props(
                        ModalButtonProps::default()
                            .ok_text(t!("export.overwrite").to_string())
                            .cancel_text(t!("common.cancel").to_string()),
                    )
                    .on_ok(move |_, _, cx| {
                        controller.update(cx, |controller, cx| {
                            controller.session.read(cx).is_current(session_id)
                                && controller.start_export(confirmed.clone(), cx)
                        })
                    })
                    .child(t!("export.overwrite_confirmation").to_string())
                    .child(div().text_sm().child(target.path.display().to_string()))
            });
        });
        true
    }
}

pub(super) fn format_duration(time: Time) -> String {
    let total_millis = (time.get().max(0.) * 1_000.).round() as u64;
    let hours = total_millis / 3_600_000;
    let minutes = total_millis % 3_600_000 / 60_000;
    let seconds = total_millis % 60_000 / 1_000;
    let millis = total_millis % 1_000;
    format!("{hours:02}:{minutes:02}:{seconds:02}.{millis:03}")
}

fn export_details(settings: &ExportSettings) -> Vec<(String, String)> {
    if settings.container == ExportContainer::Gif {
        return vec![(
            t!("export.loop").to_string(),
            if settings.gif_loop {
                t!("common.on")
            } else {
                t!("common.off")
            }
            .to_string(),
        )];
    }
    let video_bitrate_label = settings
        .video_bitrate_kbps
        .map(|bitrate| format!("{bitrate} kbps"))
        .unwrap_or_else(|| t!("export.automatic").to_string());
    let audio_label = if settings.exports_audio() {
        let channels = if settings.audio_channels == 1 {
            t!("export.mono")
        } else {
            t!("export.stereo")
        };
        let mut label = format!(
            "{} / {} kHz / {}",
            settings.audio_codec,
            settings.audio_sample_rate as f32 / 1000.,
            channels
        );
        if settings.audio_codec != AudioCodec::Flac {
            label.push_str(&format!(" / {} kbps", settings.audio_bitrate_kbps));
        }
        label
    } else {
        t!("export.no_audio").to_string()
    };
    vec![
        (
            t!("export.color_space").to_string(),
            settings.color.space.to_string(),
        ),
        (
            t!("export.bit_depth").to_string(),
            settings.color.depth.to_string(),
        ),
        (
            t!("export.color_range").to_string(),
            match settings.color.range {
                ExportColorRange::Limited => t!("export.range_limited"),
                ExportColorRange::Full => t!("export.range_full"),
            }
            .to_string(),
        ),
        (t!("export.video_bitrate").to_string(), video_bitrate_label),
        (t!("export.audio").to_string(), audio_label),
    ]
}

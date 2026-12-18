//! Workspace menu bar and export progress display.
use ::ui::{
    ActiveTheme as _, Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    menu::popup_menu::PopupMenuExt as _,
};
use gpui::{Context, Div, div, prelude::*, px};
use rust_i18n::t;

use crate::{
    app::actions::*,
    ui::workspace::{Workspace, scene_menu::scene_library_menu},
};

const MENU_BAR_HEIGHT: f32 = 30.;

impl Workspace {
    pub(crate) fn menu_bar(&self, cx: &mut Context<Self>) -> Div {
        let colors = cx.theme().colors;
        let export_progress = self.export_controller.read(cx).progress();
        let edit_timeline = self.timeline.clone();
        let edit_inspector = self.property_inspector.clone();
        let scene_focus = self.focus_handle.clone();
        div()
            .h(px(MENU_BAR_HEIGHT))
            .w_full()
            .flex_none()
            .flex()
            .items_center()
            .border_b_1()
            .border_color(colors.border)
            .bg(colors.title_bar)
            .child(
                div()
                    .h_full()
                    .min_w_0()
                    .flex_1()
                    .flex()
                    .items_center()
                    .child(
                        Button::new("file-menu")
                            .small()
                            .compact()
                            .ghost()
                            .label(t!("menu.file").to_string())
                            .popup_menu(|menu, _, _| {
                                menu.menu(t!("menu.new_project").to_string(), Box::new(NewProject))
                                    .menu(
                                        t!("menu.open_project").to_string(),
                                        Box::new(OpenProject),
                                    )
                                    .separator()
                                    .menu(t!("menu.save").to_string(), Box::new(SaveProject))
                                    .menu(t!("menu.save_as").to_string(), Box::new(SaveProjectAs))
                                    .separator()
                                    .menu(t!("menu.export").to_string(), Box::new(OpenExportDialog))
                            }),
                    )
                    .child(
                        Button::new("settings-menu")
                            .small()
                            .compact()
                            .ghost()
                            .label(t!("menu.settings").to_string())
                            .popup_menu(|menu, _, _| {
                                menu.menu(
                                    t!("menu.project_settings").to_string(),
                                    Box::new(OpenProjectSettings),
                                )
                                .menu(t!("menu.preferences").to_string(), Box::new(OpenSettings))
                            }),
                    )
                    .child(
                        Button::new("edit-menu")
                            .small()
                            .compact()
                            .ghost()
                            .label(t!("menu.edit").to_string())
                            .popup_menu(move |menu, _, cx| {
                                let timeline = edit_timeline.read(cx);
                                let can_undo = timeline.can_undo(cx);
                                let can_redo = timeline.can_redo(cx);
                                let can_copy = timeline.can_copy_items(cx);
                                let can_paste = timeline.can_paste_items(cx);
                                let can_split = timeline.can_split_selected_items(cx);
                                let can_add_effect = edit_inspector.read(cx).can_add_effect(cx);
                                menu.menu_with_disabled(
                                    t!("menu.undo").to_string(),
                                    Box::new(Undo),
                                    !can_undo,
                                )
                                .menu_with_disabled(
                                    t!("menu.redo").to_string(),
                                    Box::new(Redo),
                                    !can_redo,
                                )
                                .separator()
                                .menu_with_disabled(
                                    t!("menu.cut").to_string(),
                                    Box::new(CutSelectedItems),
                                    !can_copy,
                                )
                                .menu_with_disabled(
                                    t!("menu.copy").to_string(),
                                    Box::new(CopySelectedItems),
                                    !can_copy,
                                )
                                .menu_with_disabled(
                                    t!("menu.paste").to_string(),
                                    Box::new(PasteItems),
                                    !can_paste,
                                )
                                .separator()
                                .menu_with_disabled(
                                    t!("menu.split_items").to_string(),
                                    Box::new(SplitSelectedItems),
                                    !can_split,
                                )
                                .separator()
                                .menu(t!("menu.add_item").to_string(), Box::new(OpenItemPicker))
                                .menu_with_disabled(
                                    t!("inspector.add_effect").to_string(),
                                    Box::new(OpenEffectPicker),
                                    !can_add_effect,
                                )
                            }),
                    )
                    .child(
                        Button::new("scene-menu")
                            .small()
                            .compact()
                            .ghost()
                            .label(t!("menu.scene").to_string())
                            .popup_menu(move |menu, window, cx| {
                                menu.action_context(scene_focus.clone())
                                    .menu(
                                        t!("menu.save_scene_file").to_string(),
                                        Box::new(SaveSceneFile),
                                    )
                                    .menu(
                                        t!("menu.import_scene").to_string(),
                                        Box::new(ImportScene::default()),
                                    )
                                    .separator()
                                    .menu(
                                        t!("menu.scene_library").to_string(),
                                        Box::new(OpenSceneLibrary),
                                    )
                                    .map(|menu| {
                                        scene_library_menu(menu, scene_focus.clone(), window, cx)
                                    })
                            }),
                    )
                    .child(
                        Button::new("help-menu")
                            .small()
                            .compact()
                            .ghost()
                            .label(t!("menu.help").to_string())
                            .popup_menu(|menu, _, _| {
                                menu.menu_with_disabled(
                                    t!("menu.open_log_folder").to_string(),
                                    Box::new(OpenLogFolder),
                                    crate::logging::log_file().is_none(),
                                )
                                .separator()
                                .menu(t!("menu.about").to_string(), Box::new(OpenAboutDialog))
                            }),
                    ),
            )
            .when_some(export_progress, |this, progress| {
                let completed = progress.completed_frames;
                let total = progress.total_frames;
                let fraction = if total == 0 {
                    0.
                } else {
                    (completed.min(total) as f32 / total as f32).clamp(0., 1.)
                };
                this.child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_3()
                        .child(
                            div()
                                .text_xs()
                                .whitespace_nowrap()
                                .text_color(colors.muted_foreground)
                                .child(if progress.cancelling {
                                    t!("export.cancelling").to_string()
                                } else {
                                    t!("workspace.exporting", completed = completed, total = total)
                                        .to_string()
                                }),
                        )
                        .child(
                            div()
                                .w(px(120.))
                                .h(px(4.))
                                .rounded_full()
                                .bg(colors.border)
                                .overflow_hidden()
                                .child(
                                    div()
                                        .h_full()
                                        .w(gpui::relative(fraction))
                                        .rounded_full()
                                        .bg(colors.foreground),
                                ),
                        )
                        .child(
                            Button::new("cancel-export")
                                .small()
                                .ghost()
                                .label(t!("common.cancel").to_string())
                                .disabled(progress.cancelling)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.export_controller.update(cx, |export, cx| {
                                        export.cancel(cx);
                                    });
                                })),
                        ),
                )
            })
    }
}

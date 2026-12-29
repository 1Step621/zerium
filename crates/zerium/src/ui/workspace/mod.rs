mod initialization;
mod pockets;
pub(crate) use initialization::WorkspaceDependencies;
pub(crate) use pockets::{ItemDrag, ItemOrigin};
mod menu;
pub(crate) mod notifications;
mod scene_menu;

use ::ui::{
    ActiveTheme as _, ContextModal as _, IconName, Root, Selectable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    resizable::{ResizableState, h_resizable, resizable_panel, v_resizable},
    tab::Tab,
};
use gpui::{
    Context, FocusHandle, KeyDownEvent, KeyUpEvent, Render, Subscription, Window, div, prelude::*,
    px,
};
use rust_i18n::t;
use zerium_core::time::Frame;

use crate::{
    app::actions::*,
    ui::{
        components::operation_hints::OperationHintExt as _,
        panels::{placement::PlacementPanel, selection::AnimationSelection},
    },
};

pub(crate) const WORKSPACE_KEY_CONTEXT: &str = "ZeriumWorkspace";
pub(crate) const WORKSPACE_SHORTCUT_KEY_CONTEXT: &str = "ZeriumWorkspace && !Input";

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum InspectorTab {
    #[default]
    Properties,
    SceneSettings,
}

pub(crate) struct Workspace {
    editor: gpui::Entity<zerium_core::project::TimelineEditor>,
    pocket_windows: pockets::PocketWindows,
    timeline: gpui::Entity<crate::ui::panels::timeline::Timeline>,
    explorer: gpui::Entity<crate::ui::panels::explorer::Explorer>,
    preview: gpui::Entity<crate::ui::panels::preview::Preview>,
    scene_settings: gpui::Entity<crate::ui::panels::scene_settings::SceneSettings>,
    property_inspector: gpui::Entity<crate::ui::panels::property_inspector::PropertyInspector>,
    text_placement: gpui::Entity<PlacementPanel>,
    placement: Option<PlacementKind>,
    audio_placement: gpui::Entity<PlacementPanel>,
    audio_placement_layout: gpui::Entity<ResizableState>,
    text_placement_layout: gpui::Entity<ResizableState>,
    inspector_tab: InspectorTab,
    animation_curve: gpui::Entity<crate::ui::panels::animation_curve::AnimationCurveEditor>,
    animation_curve_layout: gpui::Entity<ResizableState>,
    animation_selection: gpui::Entity<AnimationSelection>,
    pub(crate) project_controller: gpui::Entity<crate::app::project::ProjectController>,
    export_dialog: gpui::Entity<crate::ui::dialogs::export::ExportDialog>,
    export_controller: gpui::Entity<crate::app::export::controller::ExportController>,
    notifications: gpui::Entity<crate::ui::workspace::notifications::UiNotifications>,
    forwarded_notifications: u64,
    focus_handle: FocusHandle,
    operation_hints: gpui::Entity<crate::ui::components::operation_hints::OperationHintBar>,
    _subscriptions: Vec<Subscription>,
}

impl Workspace {
    fn copy_selected_items(
        &mut self,
        _: &CopySelectedItems,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .timeline
            .update(cx, |timeline, cx| timeline.copy_selected_items(cx))
        {
            cx.notify();
        }
    }

    fn cut_selected_items(
        &mut self,
        _: &CutSelectedItems,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .timeline
            .update(cx, |timeline, cx| timeline.cut_selected_items(cx))
        {
            cx.notify();
        }
    }

    fn paste_items(&mut self, _: &PasteItems, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .timeline
            .update(cx, |timeline, cx| timeline.paste_items(window, cx))
        {
            cx.notify();
        }
    }

    fn delete_selected_item(
        &mut self,
        _: &DeleteSelectedItem,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.timeline
            .update(cx, |timeline, cx| timeline.remove_selected_item(cx));
    }

    fn split_selected_items(
        &mut self,
        _: &SplitSelectedItems,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.timeline
            .update(cx, |timeline, cx| timeline.split_selected_items(cx));
    }

    fn toggle_playback(
        &mut self,
        _: &TogglePlayback,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.timeline
            .update(cx, |timeline, cx| timeline.toggle_playback(cx));
    }

    fn toggle_playback_in_place(
        &mut self,
        _: &TogglePlaybackInPlace,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.timeline
            .update(cx, |timeline, cx| timeline.toggle_playback_in_place(cx));
    }

    fn previous_frame(&mut self, _: &PreviousFrame, _window: &mut Window, cx: &mut Context<Self>) {
        self.timeline
            .update(cx, |timeline, cx| timeline.step_frame(-Frame::ONE, cx));
    }

    fn next_frame(&mut self, _: &NextFrame, _window: &mut Window, cx: &mut Context<Self>) {
        self.timeline
            .update(cx, |timeline, cx| timeline.step_frame(Frame::ONE, cx));
    }

    fn undo(&mut self, _: &Undo, _window: &mut Window, cx: &mut Context<Self>) {
        self.timeline.update(cx, |timeline, cx| timeline.undo(cx));
    }

    fn redo(&mut self, _: &Redo, _window: &mut Window, cx: &mut Context<Self>) {
        self.timeline.update(cx, |timeline, cx| timeline.redo(cx));
    }

    fn open_export_dialog(
        &mut self,
        _: &OpenExportDialog,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.export_dialog
            .update(cx, |dialog, cx| dialog.open_dialog(None, window, cx));
    }

    fn open_log_folder(&mut self, _: &OpenLogFolder, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(path) = crate::logging::log_file() {
            cx.reveal_path(path);
        }
    }

    fn open_about_dialog(
        &mut self,
        _: &OpenAboutDialog,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        crate::ui::dialogs::about::open(window, cx);
    }

    fn open_settings(&mut self, _: &OpenSettings, window: &mut Window, cx: &mut Context<Self>) {
        crate::ui::dialogs::config::open(window, cx);
    }

    fn open_scene_library(
        &mut self,
        _: &OpenSceneLibrary,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        crate::ui::dialogs::scene_library::open(window, cx);
    }

    fn open_item_picker(
        &mut self,
        _: &OpenItemPicker,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.timeline.update(cx, |timeline, cx| {
            timeline.open_item_picker_at_cursor(window, cx)
        });
    }

    fn open_effect_picker(
        &mut self,
        _: &OpenEffectPicker,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.inspector_tab = InspectorTab::Properties;
        self.property_inspector
            .update(cx, |inspector, cx| inspector.open_effect_picker(window, cx));
        cx.notify();
    }

    fn new_project(&mut self, _: &NewProject, window: &mut Window, cx: &mut Context<Self>) {
        self.project_controller
            .update(cx, |project, cx| project.request_new(window, cx));
    }

    fn open_project(&mut self, _: &OpenProject, window: &mut Window, cx: &mut Context<Self>) {
        self.project_controller
            .update(cx, |project, cx| project.request_open(window, cx));
    }

    fn save_project(&mut self, _: &SaveProject, _window: &mut Window, cx: &mut Context<Self>) {
        self.project_controller
            .update(cx, |project, cx| project.save(cx));
    }

    fn save_project_as(&mut self, _: &SaveProjectAs, _window: &mut Window, cx: &mut Context<Self>) {
        self.project_controller
            .update(cx, |project, cx| project.save_as(cx));
    }

    fn import_scene(&mut self, action: &ImportScene, window: &mut Window, cx: &mut Context<Self>) {
        self.project_controller.update(cx, |project, cx| {
            project.import_scene(action.path.clone(), window, cx);
        });
    }

    fn placement_panel(&self, kind: PlacementKind) -> &gpui::Entity<PlacementPanel> {
        match kind {
            PlacementKind::Text => &self.text_placement,
            PlacementKind::Audio => &self.audio_placement,
        }
    }

    fn stamp_placement(&mut self, _: &StampPlacement, window: &mut Window, cx: &mut Context<Self>) {
        if window.has_active_modal(cx)
            || !self.placement.is_some_and(|kind| {
                self.placement_panel(kind)
                    .update(cx, |panel, cx| panel.stamp(cx))
            })
        {
            cx.propagate();
        }
    }

    fn open_placement(
        &mut self,
        action: &OpenPlacement,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.animation_selection
            .update(cx, |selection, cx| selection.clear(cx));
        let layer = zerium_core::project::LayerId::new(action.layer);
        self.placement_panel(action.kind)
            .update(cx, |panel, cx| panel.open_layer(layer, cx));
        self.placement = Some(action.kind);
        cx.notify();
    }

    fn save_scene_file(&mut self, _: &SaveSceneFile, _window: &mut Window, cx: &mut Context<Self>) {
        self.project_controller
            .update(cx, |project, cx| project.save_scene_file(cx));
    }

    fn open_project_settings(
        &mut self,
        _: &OpenProjectSettings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.project_controller
            .update(cx, |project, cx| project.open_settings(window, cx));
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let background = cx.theme().background;
        let timing_enabled = !window.has_active_modal(cx)
            && self
                .placement
                .is_some_and(|kind| self.placement_panel(kind).read(cx).can_stamp(cx));
        // Forward new messages to the toast layer. Only unseen messages are
        // pushed, so re-renders never duplicate toasts and the push itself
        // (which notifies the toast list, not this workspace) cannot loop.
        let seen = self.forwarded_notifications;
        let (unseen, next) = self.notifications.read(cx).unseen_since(seen);
        self.forwarded_notifications = next;
        for queued in unseen {
            window.push_notification(queued.into_notification(), cx);
        }
        window.set_window_title(&self.project_controller.read(cx).window_title(cx));
        let drawer_layer = Root::render_drawer_layer(window, cx);
        let modal_layer = Root::render_modal_layer(window, cx);
        let notification_layer = Root::render_notification_layer(window, cx);

        div()
            .id("workspace")
            .relative()
            .on_drag_move(cx.listener(Self::move_pocket))
            .key_context(if timing_enabled {
                "ZeriumWorkspace PlacementTiming"
            } else {
                WORKSPACE_KEY_CONTEXT
            })
            .track_focus(&self.focus_handle)
            .track_operation_hints(&self.operation_hints)
            .on_action(cx.listener(Self::copy_selected_items))
            .on_action(cx.listener(Self::cut_selected_items))
            .on_action(cx.listener(Self::paste_items))
            .on_action(cx.listener(Self::split_selected_items))
            .on_action(cx.listener(Self::delete_selected_item))
            .on_action(cx.listener(Self::toggle_playback))
            .on_action(cx.listener(Self::toggle_playback_in_place))
            .on_action(cx.listener(Self::previous_frame))
            .on_action(cx.listener(Self::next_frame))
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::redo))
            .on_action(cx.listener(Self::new_project))
            .on_action(cx.listener(Self::open_project))
            .on_action(cx.listener(Self::save_project))
            .on_action(cx.listener(Self::save_project_as))
            .on_action(cx.listener(Self::import_scene))
            .on_action(cx.listener(Self::open_placement))
            .on_action(cx.listener(Self::save_scene_file))
            .on_action(cx.listener(Self::open_project_settings))
            .on_action(cx.listener(Self::open_settings))
            .on_action(cx.listener(Self::open_scene_library))
            .on_action(cx.listener(Self::open_export_dialog))
            .on_action(cx.listener(|this, _: &ExportSelectedRange, window, cx| {
                if let Some(range) = this.timeline.read(cx).selected_range() {
                    this.export_dialog
                        .update(cx, |dialog, cx| dialog.open_dialog(Some(range), window, cx));
                }
            }))
            .on_action(cx.listener(Self::open_log_folder))
            .on_action(cx.listener(Self::open_about_dialog))
            .on_action(cx.listener(Self::open_item_picker))
            .on_action(cx.listener(Self::open_effect_picker))
            .on_action(cx.listener(|this, _: &HidePreviewOverlay, _, cx| {
                this.preview.update(cx, |preview, cx| {
                    preview.set_editor_overlay_hidden(true, cx);
                });
            }))
            .capture_action(cx.listener(Self::stamp_placement))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.is_held || event.keystroke.modifiers.modified() {
                    return;
                }
                if !event.keystroke.key.eq_ignore_ascii_case("l") {
                    return;
                }
                let handled = this
                    .preview
                    .update(cx, |preview, cx| preview.set_fast_forward(true, window, cx));
                if handled {
                    cx.stop_propagation();
                }
            }))
            .capture_key_up(cx.listener(|this, event: &KeyUpEvent, window, cx| {
                if event.keystroke.key.eq_ignore_ascii_case("l") {
                    let handled = this.preview.update(cx, |preview, cx| {
                        preview.set_fast_forward(false, window, cx)
                    });
                    if handled {
                        cx.stop_propagation();
                    }
                }
                if event.keystroke.key.eq_ignore_ascii_case("h") {
                    this.preview.update(cx, |preview, cx| {
                        preview.set_editor_overlay_hidden(false, cx);
                    });
                }
            }))
            .size_full()
            .flex()
            .flex_col()
            .bg(background)
            .child(self.menu_bar(cx))
            .child(
                div().flex_1().min_h_0().child(
                    v_resizable("workspace-rows")
                        .child(
                            resizable_panel().child(
                                self.pocket_drop_area("upper-panes", cx).child(
                                    h_resizable("workspace-columns")
                                        .child(
                                            resizable_panel()
                                                .size(px(300.))
                                                .size_range(px(200.)..px(600.))
                                                .child(self.explorer.clone()),
                                        )
                                        .child(resizable_panel().child(self.preview.clone()))
                                        .child(
                                            resizable_panel()
                                                .size(px(420.))
                                                .size_range(px(420.)..px(600.))
                                                .child(self.inspector_panel(cx)),
                                        ),
                                ),
                            ),
                        )
                        .child(
                            resizable_panel()
                                .size(px(400.))
                                .child(self.timeline_panels(window, cx)),
                        ),
                ),
            )
            .child(self.operation_hints.clone())
            .children(self.render_pockets(window, cx))
            .when_some(drawer_layer, |this, layer| this.child(layer))
            .when_some(modal_layer, |this, layer| this.child(layer))
            .when_some(notification_layer, |this, layer| this.child(layer))
    }
}

impl Workspace {
    fn timeline_panels(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let show_animation = self.animation_curve.read(cx).has_visible_curve(cx);
        let max_width = (window.viewport_size().width - px(300.)).min(px(1000.));
        let (layout, size, panel) = match self.placement {
            Some(kind) => (
                match kind {
                    PlacementKind::Text => &self.text_placement_layout,
                    PlacementKind::Audio => &self.audio_placement_layout,
                },
                px(520.),
                self.render_placement(kind, cx).into_any_element(),
            ),
            None => (
                &self.animation_curve_layout,
                px(800.),
                div()
                    .size_full()
                    .overflow_hidden()
                    .child(self.animation_curve.clone())
                    .into_any_element(),
            ),
        };

        h_resizable("workspace-timeline-columns")
            .state(layout.clone())
            .child(
                resizable_panel()
                    .size_range(px(300.)..gpui::Pixels::MAX)
                    .child(self.timeline.clone()),
            )
            .child(
                resizable_panel()
                    .size(size)
                    .size_range(px(200.)..max_width)
                    .visible(self.placement.is_some() || show_animation)
                    .child(self.pocket_drop_area("side-pane", cx).child(panel)),
            )
    }

    fn render_placement(&self, kind: PlacementKind, cx: &mut Context<Self>) -> gpui::Div {
        let title = match kind {
            PlacementKind::Text => t!("text_placement.title"),
            PlacementKind::Audio => t!("audio_placement.title"),
        };
        let content = self.placement_panel(kind).clone();
        div()
            .size_full()
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(
                crate::ui::components::pane::pane_header(cx.theme().colors)
                    .child(title.to_string())
                    .child(
                        Button::new("close-placement")
                            .small()
                            .compact()
                            .ghost()
                            .icon(IconName::Xmark)
                            .tooltip(t!("common.close").to_string())
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.placement = None;
                                this.focus_handle.focus(window, cx);
                                cx.notify();
                            })),
                    ),
            )
            .child(div().flex_1().min_h_0().child(content))
    }

    fn inspector_panel(&self, cx: &mut Context<Self>) -> gpui::Div {
        let tabs = [
            (InspectorTab::Properties, t!("inspector.properties")),
            (InspectorTab::SceneSettings, t!("args.scene_settings")),
        ]
        .into_iter()
        .enumerate()
        .map(|(index, (tab, label))| {
            Tab::new(label.to_string())
                .id(index)
                .small()
                .selected(self.inspector_tab == tab)
                .on_click(cx.listener(move |this, _, window, cx| {
                    if this.inspector_tab != tab {
                        match this.inspector_tab {
                            InspectorTab::Properties => this
                                .property_inspector
                                .update(cx, |panel, cx| panel.finish_number_drag(cx)),
                            InspectorTab::SceneSettings => this
                                .scene_settings
                                .update(cx, |panel, cx| panel.finish_number_drag(cx)),
                        }
                    }
                    this.inspector_tab = tab;
                    this.focus_handle.focus(window, cx);
                    cx.notify();
                }))
        });
        let content = match self.inspector_tab {
            InspectorTab::Properties => self.property_inspector.clone().into_any_element(),
            InspectorTab::SceneSettings => self.scene_settings.clone().into_any_element(),
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                crate::ui::components::pane::pane_header(cx.theme().colors)
                    .id("inspector-tabs")
                    .px_0()
                    .gap_0()
                    .justify_start()
                    .children(tabs),
            )
            .child(div().flex_1().min_h_0().overflow_hidden().child(content))
    }
}

impl gpui::Focusable for Workspace {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

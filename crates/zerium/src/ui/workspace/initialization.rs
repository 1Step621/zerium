//! Construct panels and connect them to their shared editor and controllers.
use gpui::AppContext as _;

use crate::{
    app::transport::TransportMode,
    ui::{
        panels::selection::{AnimationSelection, InspectorSelection},
        workspace::*,
    },
};

/// Shared services supplied by the application at window creation.
pub(crate) struct WorkspaceDependencies {
    pub(crate) editor: gpui::Entity<zerium_core::project::TimelineEditor>,
    pub(crate) transport: gpui::Entity<crate::app::transport::TransportController>,
    pub(crate) session: gpui::Entity<crate::app::project::ProjectSession>,
    pub(crate) notifications: gpui::Entity<notifications::UiNotifications>,
    pub(crate) render_runtime: gpui::Entity<crate::app::rendering::RenderRuntime>,
    pub(crate) file_selection:
        gpui::Entity<crate::app::project::file_selection::FileSelectionController>,
    pub(crate) project_controller: gpui::Entity<crate::app::project::ProjectController>,
    pub(crate) export_controller: gpui::Entity<crate::app::export::controller::ExportController>,
}

impl Workspace {
    pub(crate) fn new(
        dependencies: WorkspaceDependencies,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let WorkspaceDependencies {
            editor,
            transport,
            session,
            notifications,
            render_runtime,
            file_selection,
            project_controller,
            export_controller,
        } = dependencies;
        let plugins = editor.read(cx).plugin_registry().clone();
        let animation_selection = cx.new(|cx| AnimationSelection::new(&editor, &session, cx));
        let inspector_selection = cx.new(|cx| InspectorSelection::new(&editor, &session, cx));
        let timeline = cx.new(|cx| {
            crate::ui::panels::timeline::Timeline::new(
                editor.clone(),
                transport.clone(),
                animation_selection.clone(),
                session.clone(),
                notifications.clone(),
                cx,
            )
        });
        let preview = cx.new(|cx| {
            crate::ui::panels::preview::Preview::new(
                crate::ui::panels::preview::PreviewDependencies {
                    editor: editor.clone(),
                    transport: transport.clone(),
                    session: session.clone(),
                    notifications: notifications.clone(),
                    render_runtime: render_runtime.clone(),
                    inspector_selection: inspector_selection.clone(),
                },
                window,
                cx,
            )
        });
        let explorer = cx.new(|cx| {
            crate::ui::panels::explorer::Explorer::new(
                plugins.clone(),
                session.clone(),
                notifications.clone(),
                cx,
            )
        });
        let animation_curve = cx.new(|cx| {
            crate::ui::panels::animation_curve::AnimationCurveEditor::new(
                editor.clone(),
                transport.clone(),
                animation_selection.clone(),
                cx,
            )
        });
        let scene_settings = cx.new(|cx| {
            crate::ui::panels::scene_settings::SceneSettings::new(
                editor.clone(),
                session.clone(),
                notifications.clone(),
                file_selection.clone(),
                cx,
            )
        });
        let property_inspector = cx.new(|cx| {
            crate::ui::panels::property_inspector::PropertyInspector::new(
                editor.clone(),
                inspector_selection.clone(),
                animation_selection.clone(),
                file_selection.clone(),
                session.clone(),
                notifications.clone(),
                cx,
            )
        });
        let mut placement_panel = |kind| {
            cx.new(|cx| {
                PlacementPanel::new(
                    kind,
                    editor.clone(),
                    transport.clone(),
                    session.clone(),
                    notifications.clone(),
                    cx,
                )
            })
        };
        let text_placement = placement_panel(PlacementKind::Text);
        let audio_placement = placement_panel(PlacementKind::Audio);
        let export_dialog = cx.new(|cx| {
            crate::ui::dialogs::export::ExportDialog::new(
                editor.clone(),
                export_controller.clone(),
                session.clone(),
                notifications.clone(),
                cx,
            )
        });
        let operation_hints = cx.new({
            let transport = transport.clone();
            move |_| {
                use crate::ui::components::operation_hints::{Hint, OperationHintBar};
                OperationHintBar::new(move |_, cx| {
                    let (toggle_label, in_place_label) =
                        if let TransportMode::Playing(_) = transport.read(cx).mode() {
                            (
                                rust_i18n::t!("hints.stop_return"),
                                rust_i18n::t!("hints.stop_here"),
                            )
                        } else {
                            (
                                rust_i18n::t!("timeline.play"),
                                rust_i18n::t!("timeline.play"),
                            )
                        };
                    vec![
                        Hint::action(TogglePlayback, toggle_label.to_string()),
                        Hint::action(TogglePlaybackInPlace, in_place_label.to_string()),
                    ]
                })
            }
        });
        let close_project_controller = project_controller.clone();
        let close_window_lifetime_guard = preview.read(cx).window_lifetime_guard();
        let subscriptions = vec![
            cx.observe(&animation_selection, |this, selection, cx| {
                if selection.read(cx).address().is_some() {
                    this.placement = None;
                }
                cx.notify();
            }),
            cx.observe(&editor, |_, _, cx| cx.notify()),
            cx.observe(&project_controller, |_, _, cx| cx.notify()),
            cx.observe(&export_controller, |_, _, cx| cx.notify()),
            cx.observe(&export_dialog, |_, _, cx| cx.notify()),
            cx.observe(&notifications, |_, _, cx| cx.notify()),
        ];
        let workspace = Self {
            editor,
            pocket_windows: Default::default(),
            timeline,
            explorer,
            preview,
            property_inspector,
            scene_settings,
            text_placement,
            placement: None,
            audio_placement,
            audio_placement_layout: ::ui::resizable::ResizableState::new(cx),
            text_placement_layout: ::ui::resizable::ResizableState::new(cx),
            inspector_tab: Default::default(),
            animation_curve,
            animation_curve_layout: ::ui::resizable::ResizableState::new(cx),
            animation_selection,
            project_controller,
            export_controller,
            export_dialog,
            notifications,
            forwarded_notifications: 0,
            focus_handle: cx.focus_handle(),
            operation_hints,
            _subscriptions: subscriptions,
        };
        window.on_window_should_close(cx, move |window, cx| {
            let _keep_native_window_alive = &close_window_lifetime_guard;
            close_project_controller.update(cx, |project, cx| project.should_close(window, cx))
        });
        workspace
    }
}

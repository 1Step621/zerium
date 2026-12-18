//! Compose application services for one window and supply them to its workspace.
use gpui::{App, AppContext as _, Entity, Window};
use zerium_core::{project::TimelineEditor, time::FrameRate};

use crate::{
    app::{
        export::controller::ExportController,
        plugins,
        project::{
            ProjectController, ProjectSession, file_selection::FileSelectionController,
            media::MediaMetadataController,
        },
        rendering::RenderRuntime,
        transport::TransportController,
    },
    engine::output::audio::AudioPlaybackEngine,
    ui::workspace::{Workspace, WorkspaceDependencies, notifications::UiNotifications},
};

pub(crate) fn create_workspace(window: &mut Window, cx: &mut App) -> Entity<Workspace> {
    let plugins = plugins::plugins();
    let plugin_shaders = zerium_shader::validate_plugins(plugins::library())
        .expect("bundled plugin shaders must validate");
    let render_runtime = cx.new(|_| RenderRuntime::new(plugin_shaders));
    let editor = cx.new(|_| TimelineEditor::new(FrameRate::FPS_30, plugins));
    let session = cx.new(|_| ProjectSession::default());
    let notifications = cx.new(|_| UiNotifications::default());
    let audio_playback = cx.new(|_| AudioPlaybackEngine::default());
    let transport =
        cx.new(|_| TransportController::new(editor.clone(), audio_playback, notifications.clone()));
    let media_metadata = cx.new(|cx| {
        MediaMetadataController::new(editor.clone(), session.clone(), notifications.clone(), cx)
    });
    let file_selection = cx.new(|cx| {
        FileSelectionController::new(
            editor.clone(),
            media_metadata,
            session.clone(),
            notifications.clone(),
            cx,
        )
    });
    let project_controller = cx.new(|_| {
        ProjectController::new(
            editor.clone(),
            transport.clone(),
            session.clone(),
            notifications.clone(),
        )
    });
    let export_controller = cx.new(|cx| {
        ExportController::new(
            editor.clone(),
            render_runtime.clone(),
            session.clone(),
            notifications.clone(),
            cx,
        )
    });
    let dependencies = WorkspaceDependencies {
        editor,
        transport,
        session,
        notifications,
        render_runtime,
        file_selection,
        project_controller,
        export_controller,
    };
    cx.new(|cx| Workspace::new(dependencies, window, cx))
}

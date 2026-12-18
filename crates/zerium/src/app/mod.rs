use std::{cell::RefCell, path::PathBuf, rc::Rc, sync::Arc};

use ::ui::Root;
use gpui::{
    App, AppContext as _, Application, Bounds, Focusable as _, WindowBounds, WindowIcon,
    WindowOptions, px, size,
};

use self::storage::{config::ConfigStore, state::StateStore};
use crate::engine::GpuContext;

pub(crate) mod actions;
pub(crate) mod copy_buffer;
pub(crate) mod export;
pub(crate) mod plugins;
pub(crate) mod preview;
pub(crate) mod project;
pub(crate) mod rendering;
pub(crate) mod storage;
pub(crate) mod transport;
mod update;
mod window;

pub(crate) use update::{initialize as initialize_updates, start as start_updates};

const WINDOW_ICON_PNG: &[u8] = include_bytes!("../../../../assets/zerium.png");

pub(crate) fn run(initial_project: Option<PathBuf>) {
    let config = ConfigStore::load_config();
    let state = StateStore::load("state.json");
    let language = config
        .as_ref()
        .ok()
        .and_then(|store| store.value().language.as_deref());
    crate::i18n::initialize(language);
    let wgpu_options = wgpu_options();
    let application =
        Application::with_wgpu_options_and_locale(wgpu_options, Some(crate::i18n::locale()));
    let open_project = Rc::new(RefCell::new(None::<Box<dyn FnMut(PathBuf)>>));
    application.on_open_urls({
        let open_project = open_project.clone();
        move |urls| {
            let path = urls.into_iter().find_map(|url| {
                let path = url::Url::parse(&url).ok()?.to_file_path().ok()?;
                path.extension()
                    .and_then(|extension| extension.to_str())
                    .is_some_and(|extension| {
                        extension.eq_ignore_ascii_case(
                            zerium_core::project::persistence::PROJECT_EXTENSION,
                        )
                    })
                    .then_some(path)
            });
            if let (Some(path), Some(open_project)) = (path, open_project.borrow_mut().as_mut()) {
                open_project(path);
            }
        }
    });
    application
        .with_assets(::ui::assets::Assets)
        .run(move |cx: &mut App| {
            // Plugin scanning can take seconds with a cold registry. Start it
            // before the first import without blocking the UI thread.
            cx.background_spawn(async {
                if let Err(error) = crate::engine::initialize_gstreamer() {
                    log::warn!("GStreamer initialization failed: {error}");
                }
            })
            .detach();
            match config {
                Ok(store) => cx.set_global(store),
                Err(error) => log::warn!("Could not load config.json: {error}"),
            }
            match state {
                Ok(store) => cx.set_global(store),
                Err(error) => log::warn!("Could not load state.json: {error}"),
            }
            crate::app::start_updates(cx);
            ::ui::init(cx);
            crate::ui::theme::install(cx);
            actions::bind_keys(cx);
            let bounds = Bounds::centered(None, size(px(1180.), px(780.)), cx);
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_min_size: Some(size(px(720.), px(520.))),
                    app_icon: Some(
                        WindowIcon::from_png_bytes(WINDOW_ICON_PNG)
                            .expect("bundled window icon must be a valid PNG"),
                    ),
                    ..Default::default()
                },
                move |window, cx| {
                    window.set_window_title("Zerium");
                    let workspace = window::create_workspace(window, cx);
                    let project_controller = workspace.read(cx).project_controller.clone();
                    if let Some(path) = initial_project {
                        project_controller.update(cx, |project, cx| {
                            project.request_open_path(path, window, cx);
                        });
                    }
                    let mut app = cx.to_async();
                    let window_handle = window.window_handle();
                    *open_project.borrow_mut() = Some(Box::new({
                        let project_controller = project_controller.clone();
                        move |path| {
                            if let Err(error) = app.update_window(window_handle, |_, window, cx| {
                                project_controller.update(cx, |project, cx| {
                                    project.request_open_path(path, window, cx);
                                });
                                window.activate_window();
                            }) {
                                log::error!(
                                    "failed to open project from system notification: {error}"
                                );
                            }
                        }
                    }));
                    workspace.focus_handle(cx).focus(window, cx);
                    window.defer(cx, crate::ui::dialogs::support::show_startup_reminder);
                    cx.new(|cx| Root::new(workspace.into(), window, cx))
                },
            )
            .expect("failed to open the application window");

            cx.activate(true);
        });
}

fn wgpu_options() -> gpui::WgpuOptions {
    gpui::WgpuOptions {
        preferred_backends: if cfg!(target_os = "macos") {
            wgpu::Backends::METAL
        } else {
            wgpu::Backends::VULKAN
        },
        device_factory: Some(Arc::new(|adapter, descriptor| {
            log::info!("GPU adapter: {:?}", adapter.get_info());
            GpuContext::request(adapter, descriptor)
                .map(|gpu| (gpu.device, gpu.queue))
                .map_err(Into::into)
        })),
        ..Default::default()
    }
}

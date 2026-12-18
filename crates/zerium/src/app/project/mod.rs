mod editor;
mod file;
pub(crate) mod file_selection;
pub(crate) mod import;
pub(crate) mod media;
mod scene;
mod session;

use std::path::{Path, PathBuf};

pub(crate) use editor::TimelineEditorEntityExt;
pub(crate) use file::validate_scene_file;
use gpui::{
    AnyWindowHandle, App, AppContext as _, Context, Entity, PathPromptOptions, Task, Window,
};
use rust_i18n::t;
pub(crate) use session::{
    ProjectActivity, ProjectOperation, ProjectSession, ProjectSessionEntityExt, ProjectSessionId,
};
use zerium_core::{
    project::{
        ProjectResolution, SceneId, TimelineEditor,
        persistence::{LoadedDocument, LoadedProject, PROJECT_EXTENSION, SCENE_FILE_SUFFIX},
    },
    time::{Frame, FrameRate},
};

use self::file as project_files;
use crate::{
    app::transport::TransportController,
    ui::{dialogs::project as project_dialog, workspace::notifications::UiNotifications},
};

#[derive(Clone, Copy)]
enum OpenMode {
    Auto,
    SceneOnly,
}

#[derive(Clone)]
enum PendingProjectChange {
    New,
    Open(PathBuf, Box<LoadedProject>),
}

#[derive(Clone, Copy)]
enum SaveRequest {
    Save,
    SaveAs,
    SaveAndExit(AnyWindowHandle),
    Scene(SceneId),
}

#[derive(Clone, Copy)]
enum SaveDocument {
    Project,
    Scene(SceneId),
}

impl SaveDocument {
    fn ensure_extension(self, path: &mut PathBuf) {
        match self {
            Self::Project if !has_extension(path, PROJECT_EXTENSION) => {
                path.set_extension(PROJECT_EXTENSION);
            }
            Self::Scene(_)
                if !path.file_name().is_some_and(|name| {
                    name.to_string_lossy()
                        .to_ascii_lowercase()
                        .ends_with(SCENE_FILE_SUFFIX)
                }) =>
            {
                path.set_extension(SCENE_FILE_SUFFIX.trim_start_matches('.'));
            }
            _ => {}
        }
    }
}

pub(crate) struct ProjectController {
    editor: Entity<TimelineEditor>,
    transport: Entity<TransportController>,
    session: Entity<ProjectSession>,
    notifications: Entity<UiNotifications>,
    operation: Option<ProjectOperation>,
    _task: Task<()>,
}

impl ProjectController {
    pub(crate) fn new(
        editor: Entity<TimelineEditor>,
        transport: Entity<TransportController>,
        session: Entity<ProjectSession>,
        notifications: Entity<UiNotifications>,
    ) -> Self {
        Self {
            editor,
            transport,
            session,
            notifications,
            operation: None,
            _task: Task::ready(()),
        }
    }

    pub(crate) fn request_new(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.request_project_change(PendingProjectChange::New, window, cx);
    }

    pub(crate) fn request_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open(None, OpenMode::Auto, window, cx);
    }

    pub(crate) fn request_open_path(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open(Some(path), OpenMode::Auto, window, cx);
    }

    pub(crate) fn import_scene(
        &mut self,
        path: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open(path, OpenMode::SceneOnly, window, cx);
    }

    pub(crate) fn save(&mut self, cx: &mut Context<Self>) {
        self.save_to(SaveRequest::Save, cx);
    }

    pub(crate) fn save_as(&mut self, cx: &mut Context<Self>) {
        self.save_to(SaveRequest::SaveAs, cx);
    }

    pub(crate) fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.operation.is_none() {
            project_dialog::open_settings(
                &self.editor,
                &self.transport,
                &self.notifications,
                window,
                cx,
            );
        }
    }

    fn is_dirty(&self, cx: &App) -> bool {
        self.session
            .read(cx)
            .is_dirty(self.editor.read(cx).project_revision())
    }

    pub(crate) fn window_title(&self, cx: &App) -> String {
        let dirty = self.is_dirty(cx);
        let name = self
            .session
            .read(cx)
            .path()
            .and_then(Path::file_stem)
            .map(|name| name.to_string_lossy());
        match name {
            Some(name) => format!("{}{} — Zerium", if dirty { "*" } else { "" }, name),
            None => format!("{}Zerium", if dirty { "*" } else { "" }),
        }
    }

    fn begin_operation(
        &mut self,
        activity: ProjectActivity,
        cx: &mut Context<Self>,
    ) -> Option<ProjectOperation> {
        if self.operation.is_some() {
            return None;
        }
        let operation = self.session.begin_operation(cx, activity);
        self.operation = Some(operation);
        cx.notify();
        Some(operation)
    }

    fn finish_operation(&mut self, operation: ProjectOperation, cx: &mut Context<Self>) -> bool {
        if self.operation != Some(operation) {
            return false;
        }
        self.operation = None;
        let current = self.session.finish_operation(cx, operation);
        cx.notify();
        current
    }

    fn replace_project(
        &mut self,
        path: Option<PathBuf>,
        update: impl FnOnce(&mut TimelineEditor),
        cx: &mut Context<Self>,
    ) {
        self.transport
            .update(cx, |transport, cx| transport.reset_for_project_change(cx));
        self.editor.update(cx, |editor, cx| {
            update(editor);
            cx.notify();
        });
        let revision = self.editor.read(cx).project_revision();
        self.session.update(cx, |session, cx| {
            session.advance(path, revision);
            cx.notify();
        });
        cx.notify();
    }

    fn request_project_change(
        &mut self,
        operation: PendingProjectChange,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.operation.is_some() {
            return;
        }
        if !self.is_dirty(cx) {
            self.perform_project_change(operation, cx);
            return;
        }

        let controller = cx.entity();
        project_dialog::confirm_discard(window, cx, move |_, cx| {
            controller.update(cx, |controller, cx| {
                controller.perform_project_change(operation.clone(), cx);
            });
        });
    }

    fn perform_project_change(&mut self, operation: PendingProjectChange, cx: &mut Context<Self>) {
        if self.operation.is_some() {
            return;
        }
        match operation {
            PendingProjectChange::New => self.new_project(cx),
            PendingProjectChange::Open(path, project) => {
                self.replace_project(Some(path.clone()), |editor| project.apply(editor), cx);
                self.notifications.update(cx, |notifications, cx| {
                    notifications.push_success(
                        t!(
                            "project.load_complete",
                            name = path
                                .file_name()
                                .map(|name| name.to_string_lossy())
                                .unwrap_or_default()
                        )
                        .to_string(),
                        cx,
                    );
                });
            }
        }
    }

    fn new_project(&mut self, cx: &mut Context<Self>) {
        self.replace_project(
            None,
            |editor| {
                editor.reset(ProjectResolution::DEFAULT, FrameRate::FPS_30, Frame::ZERO);
            },
            cx,
        );
    }

    fn open(
        &mut self,
        path: Option<PathBuf>,
        mode: OpenMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (activity, prompt) = match mode {
            OpenMode::Auto => (ProjectActivity::Load, t!("project.open_prompt").to_string()),
            OpenMode::SceneOnly => (
                ProjectActivity::Import,
                t!("scene.import_prompt").to_string(),
            ),
        };
        let Some(operation) = self.begin_operation(activity, cx) else {
            return;
        };
        let plugins = self.editor.read(cx).plugin_registry().clone();
        let session = self.session.clone();
        self._task = cx.spawn_in(window, async move |controller, cx| {
            let result: Result<_, String> = async {
                let path = match path {
                    Some(path) => Some(path),
                    None => {
                        let receiver = cx
                            .update(|_, cx| {
                                cx.prompt_for_paths(PathPromptOptions {
                                    files: true,
                                    directories: false,
                                    multiple: false,
                                    prompt: Some(prompt.into()),
                                })
                            })
                            .map_err(|error| {
                                t!("project.file_picker_failed", error = error).to_string()
                            })?;
                        receiver
                            .await
                            .map_err(|error| {
                                t!("project.file_picker_failed", error = error).to_string()
                            })?
                            .map_err(|error| {
                                t!("project.select_file_failed", error = error).to_string()
                            })?
                            .and_then(|paths| paths.into_iter().next())
                    }
                };
                let Some(path) = path else {
                    return Ok(None);
                };
                if !has_extension(&path, PROJECT_EXTENSION) {
                    return Err(
                        t!("project.extension_prompt", extension = PROJECT_EXTENSION).to_string(),
                    );
                }
                if !session.read_with(cx, |session, _| session.operation_is_current(operation)) {
                    return Ok(None);
                }
                let input = path.clone();
                let project = cx
                    .background_spawn(async move { project_files::load(&input, &plugins) })
                    .await
                    .map_err(|error| match mode {
                        OpenMode::Auto => t!("project.load_failed", error = error).to_string(),
                        OpenMode::SceneOnly => t!("scene.import_failed", error = error).to_string(),
                    })?;
                if let (OpenMode::SceneOnly, LoadedDocument::Project(_)) = (mode, &project) {
                    return Err(t!("scene.expected_file").to_string());
                }
                Ok(Some((path, project)))
            }
            .await;
            controller
                .update_in(cx, |controller, window, cx| {
                    if !controller.finish_operation(operation, cx) {
                        return;
                    }
                    match result {
                        Ok(Some((path, LoadedDocument::Project(project)))) => {
                            controller.request_project_change(
                                PendingProjectChange::Open(path, Box::new(project)),
                                window,
                                cx,
                            );
                        }
                        Ok(Some((_, LoadedDocument::Scene(scene)))) => {
                            controller.apply_scene(scene, cx);
                        }
                        Ok(None) => {}
                        Err(error) => controller
                            .notifications
                            .update(cx, |notifications, cx| notifications.push(error, cx)),
                    }
                })
                .ok();
        });
    }

    pub(crate) fn save_scene_file(&mut self, cx: &mut Context<Self>) {
        let root = self.editor.read(cx).active_scene_id();
        self.save_to(SaveRequest::Scene(root), cx);
    }

    fn save_to(&mut self, request: SaveRequest, cx: &mut Context<Self>) {
        let Some(operation) = self.begin_operation(ProjectActivity::Save, cx) else {
            return;
        };
        let current_path = self.session.read(cx).path().map(Path::to_path_buf);
        let (document, path) = match request {
            SaveRequest::Save | SaveRequest::SaveAndExit(_) => {
                (SaveDocument::Project, current_path.clone())
            }
            SaveRequest::SaveAs => (SaveDocument::Project, None),
            SaveRequest::Scene(root) => (SaveDocument::Scene(root), None),
        };
        let editor = self.editor.read(cx);
        let suggested_name = match document {
            SaveDocument::Project => current_path
                .as_deref()
                .and_then(Path::file_name)
                .and_then(|name| name.to_str())
                .unwrap_or("project.zero")
                .to_owned(),
            SaveDocument::Scene(root) => {
                let name: String = editor
                    .scene(root)
                    .expect("active scene exists")
                    .name()
                    .chars()
                    .map(|ch| {
                        if ch.is_control() || "<>:\"/\\|?*".contains(ch) {
                            '_'
                        } else {
                            ch
                        }
                    })
                    .collect();
                format!("{name}{SCENE_FILE_SUFFIX}")
            }
        };
        // Save As captures after path selection; Save and Save Scene capture now.
        let snapshot = (path.is_some() || matches!(document, SaveDocument::Scene(_)))
            .then(|| editor.snapshot());
        let editor = self.editor.clone();
        let session = self.session.clone();
        self._task = cx.spawn(async move |controller, cx| {
            let result: Result<_, String> = async {
                let path = match path {
                    Some(path) => Some(path),
                    None => {
                        let initial_directory = current_path
                            .as_deref()
                            .and_then(Path::parent)
                            .map(Path::to_path_buf)
                            .or_else(|| std::env::current_dir().ok())
                            .unwrap_or_else(|| PathBuf::from("."));
                        let receiver = cx.update(|cx| {
                            cx.prompt_for_new_path(&initial_directory, Some(&suggested_name))
                        });
                        receiver
                            .await
                            .map_err(|error| {
                                t!("project.destination_picker_failed", error = error).to_string()
                            })?
                            .map_err(|error| {
                                t!("project.select_destination_failed", error = error).to_string()
                            })?
                    }
                };
                let Some(mut path) = path else {
                    return Ok(None);
                };
                document.ensure_extension(&mut path);
                if !session.read_with(cx, |session, _| session.operation_is_current(operation)) {
                    return Ok(None);
                }
                let snapshot =
                    snapshot.unwrap_or_else(|| editor.read_with(cx, |editor, _| editor.snapshot()));
                let revision = snapshot.project_revision();
                let output = path.clone();
                cx.background_spawn(async move {
                    match document {
                        SaveDocument::Project => project_files::save(&snapshot, &output),
                        SaveDocument::Scene(root) => {
                            project_files::save_scene(&snapshot, root, &output)
                        }
                    }
                })
                .await
                .map_err(|error| match document {
                    SaveDocument::Project => t!("project.save_failed", error = error).to_string(),
                    SaveDocument::Scene(_) => t!("scene.save_failed", error = error).to_string(),
                })?;
                Ok(Some((path, revision)))
            }
            .await;
            controller
                .update(cx, |controller, cx| {
                    if !controller.finish_operation(operation, cx) {
                        return;
                    }
                    match result {
                        Ok(Some((path, revision))) => {
                            if matches!(document, SaveDocument::Project) {
                                controller.session.update(cx, |session, cx| {
                                    session.mark_saved(Some(path.clone()), revision);
                                    cx.notify();
                                });
                            }
                            if let SaveRequest::SaveAndExit(handle) = request {
                                // The editor can change while the snapshot is being written.
                                // Recheck the normal close guards after releasing this update.
                                let project = cx.entity();
                                cx.defer(move |cx| {
                                    let _ = handle.update(cx, |_, window, cx| {
                                        if project.update(cx, |project, cx| {
                                            project.should_close(window, cx)
                                        }) {
                                            window.remove_window();
                                        }
                                    });
                                });
                                return;
                            }
                            let name = path
                                .file_name()
                                .map(|name| name.to_string_lossy())
                                .unwrap_or_default();
                            let message = match document {
                                SaveDocument::Project => t!("project.save_complete", name = name),
                                SaveDocument::Scene(_) => t!("scene.save_complete", name = name),
                            };
                            controller.notifications.update(cx, |notifications, cx| {
                                notifications.push_success(message.to_string(), cx);
                            });
                        }
                        Ok(None) => {}
                        Err(error) => controller
                            .notifications
                            .update(cx, |notifications, cx| notifications.push(error, cx)),
                    }
                })
                .ok();
        });
    }

    pub(crate) fn should_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let activities = self.session.read(cx).busy_activities();
        if !activities.is_empty() {
            let activity = activities
                .iter()
                .map(|activity| match activity {
                    ProjectActivity::Import => t!("project.import_activity").to_string(),
                    ProjectActivity::SelectFile => t!("project.select_file_activity").to_string(),
                    ProjectActivity::Save => t!("project.save_activity").to_string(),
                    ProjectActivity::Load => t!("project.load_activity").to_string(),
                    ProjectActivity::Export => t!("project.export_activity").to_string(),
                })
                .collect::<Vec<_>>()
                .join("・");
            self.notifications.update(cx, |notifications, cx| {
                notifications.push(
                    t!("project.wait_activity", activity = activity).to_string(),
                    cx,
                );
            });
            return false;
        }
        if !self.is_dirty(cx) {
            return true;
        }

        let project = cx.entity();
        project_dialog::confirm_exit(window, cx, move |window, cx| {
            project.update(cx, |project, cx| {
                project.save_to(SaveRequest::SaveAndExit(window.window_handle()), cx)
            });
        });
        false
    }
}

fn has_extension(path: &Path, expected: &str) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case(expected))
}

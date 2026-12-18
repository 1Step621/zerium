use gpui::{Context, DragMoveEvent, ExternalPaths, SharedString, Window};
use rust_i18n::t;
use zerium_core::{project::LayerId, time::Frame};

use crate::{
    app::project::import::{FileImport, FileImportTarget, import_files},
    ui::panels::{SceneScope, timeline::Timeline},
};

impl Timeline {
    pub(crate) fn update_file_drop_target<T>(
        &mut self,
        layer_index: usize,
        event: &DragMoveEvent<T>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if !event.bounds.contains(&event.event.position) {
            return;
        }

        let local_x = f32::from(event.event.position.x - event.bounds.origin.x);
        let viewport_width = f32::from(event.bounds.size.width).max(1.);
        let mut start = self.viewport.frame_at_x(local_x, 0., viewport_width);
        if !window.modifiers().alt {
            start = self.snap_frame(start, &[], cx);
        }
        let target = FileDropTarget {
            layer: LayerId::new(layer_index as u64),
            start,
        };
        if self.file_drop_target != Some(target) {
            self.file_drop_target = Some(target);
            cx.notify();
        }
    }

    pub(crate) fn clear_file_drop_target(
        &mut self,
        layer_index: usize,
        hovered: bool,
        cx: &mut Context<Self>,
    ) {
        if !hovered
            && self
                .file_drop_target
                .is_some_and(|target| target.layer == LayerId::new(layer_index as u64))
        {
            self.file_drop_target = None;
            cx.notify();
        }
    }

    pub(crate) fn drop_external_files(
        &mut self,
        layer_index: usize,
        paths: &ExternalPaths,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let plugins = self.editor.read(cx).plugin_registry().clone();
        let files = paths
            .paths()
            .iter()
            .filter_map(|path| {
                FileImportTarget::for_path(path, &plugins).map(|target| FileImport {
                    path: path.clone(),
                    target,
                })
            })
            .collect();
        self.drop_files(layer_index, files, window, cx);
    }

    pub(crate) fn drop_files(
        &mut self,
        layer_index: usize,
        files: Vec<FileImport>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if files.is_empty() {
            self.file_drop_target = None;
            cx.notify();
            return;
        }
        let layer = LayerId::new(layer_index as u64);
        let raw_pointer = self.pointer_frame(f32::from(window.mouse_position().x), window);
        let start = if window.modifiers().alt {
            raw_pointer
        } else {
            self.file_drop_target
                .filter(|target| target.layer == layer)
                .map(|target| target.start)
                .unwrap_or_else(|| self.snap_frame(raw_pointer, &[], cx))
        };
        self.file_drop_target = None;
        window.focus(&self.focus_handle, cx);
        self.file_drop_error = None;

        let scope = SceneScope::read(&self.session, &self.editor, cx);
        let request = import_files(
            files,
            layer,
            start,
            self.editor.clone(),
            self.session.clone(),
            cx,
        );
        cx.spawn(async move |timeline, cx| {
            let Some(outcome) = request.await else {
                return;
            };
            let changed = !outcome.added.is_empty();
            let mut errors = outcome.errors;
            let error = if errors.is_empty() {
                None
            } else if errors.len() == 1 {
                Some(SharedString::from(errors.remove(0)))
            } else {
                Some(SharedString::from(
                    t!(
                        "timeline.import_failed_count",
                        count = errors.len(),
                        details = errors.join(" / ")
                    )
                    .to_string(),
                ))
            };
            let _ = timeline.update(cx, |timeline, cx| {
                if SceneScope::read(&timeline.session, &timeline.editor, cx) != scope {
                    return;
                }
                if let Some(message) = error.clone() {
                    timeline
                        .notifications
                        .update(cx, |notifications, cx| notifications.push(message, cx));
                }
                timeline.file_drop_error = error;
                if changed || timeline.file_drop_error.is_some() {
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FileDropTarget {
    pub(crate) layer: LayerId,
    pub(crate) start: Frame,
}

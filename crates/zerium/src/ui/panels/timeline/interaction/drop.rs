use gpui::{Context, DragMoveEvent, ExternalPaths, SharedString, Window};
use rust_i18n::t;
use zerium_core::{
    project::{ItemId, LayerId, PocketId},
    time::Frame,
};

use crate::{
    app::project::TimelineEditorEntityExt as _,
    app::project::import::{FileImport, FileImportTarget, import_files},
    ui::panels::{SceneScope, timeline::Timeline},
};

impl Timeline {
    pub(crate) fn update_drop_target<T>(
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
        let target = DropTarget {
            layer: LayerId::new(layer_index as u64),
            start,
        };
        if self.drop_target != Some(target) {
            self.drop_target = Some(target);
            cx.notify();
        }
    }

    pub(crate) fn clear_drop_target(
        &mut self,
        layer_index: usize,
        hovered: bool,
        cx: &mut Context<Self>,
    ) {
        if !hovered
            && self
                .drop_target
                .is_some_and(|target| target.layer == LayerId::new(layer_index as u64))
        {
            self.drop_target = None;
            cx.notify();
        }
    }

    fn take_drop_target(
        &mut self,
        layer_index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> DropTarget {
        let layer = LayerId::new(layer_index as u64);
        let raw_pointer = self.pointer_frame(f32::from(window.mouse_position().x), window);
        let start = if window.modifiers().alt {
            raw_pointer
        } else {
            self.drop_target
                .filter(|target| target.layer == layer)
                .map(|target| target.start)
                .unwrap_or_else(|| self.snap_frame(raw_pointer, &[], cx))
        };
        self.drop_target = None;
        window.focus(&self.focus_handle, cx);
        self.file_drop_error = None;

        DropTarget { layer, start }
    }

    pub(crate) fn drop_pocket_item(
        &mut self,
        layer_index: usize,
        pocket: PocketId,
        item: ItemId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let DropTarget { layer, start } = self.take_drop_target(layer_index, window, cx);
        self.stop_playback(cx);
        if !self.editor.update_if_changed(cx, |editor| {
            editor.place_pocket_item(pocket, item, layer, start, window.modifiers().control)
        }) {
            self.notifications.update(cx, |notices, cx| {
                notices.push(t!("pocket.cannot_place").to_string(), cx)
            });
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
            self.drop_target = None;
            cx.notify();
            return;
        }
        let DropTarget { layer, start } = self.take_drop_target(layer_index, window, cx);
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
pub(crate) struct DropTarget {
    pub(crate) layer: LayerId,
    pub(crate) start: Frame,
}

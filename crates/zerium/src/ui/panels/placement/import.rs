//! Dialog lifetime, background preparation and atomic insertion of placement rows.
use rust_i18n::t;
use zerium_core::{
    media::ImportedFile,
    project::{ItemCreation, PropertyOverride, TimelineEditError},
    time::Time,
};

use super::*;
use crate::app::project::{
    ProjectActivity,
    import::{import_defaults, prepare_audio_folder},
};

enum Batch {
    Audio(Vec<ImportedFile>),
    Text { target: TextTarget, text: String },
}

impl PlacementPanel {
    pub(super) fn prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(layer) = self.layer else {
            return;
        };
        if self.import_task.is_some() {
            return;
        }
        let dialog = rfd::AsyncFileDialog::new().set_parent(window);
        match &self.source {
            Source::Audio => {
                let plugins = self.editor.read(cx).plugin_registry().clone();
                let folder = dialog
                    .set_title(t!("audio_placement.title").to_string())
                    .pick_folder();
                self.start_import(
                    layer,
                    folder,
                    move |path| prepare_audio_folder(path, &plugins).map(Batch::Audio),
                    window,
                    cx,
                );
            }
            Source::Text { target, .. } => {
                let Some(target) = target
                    .as_ref()
                    .filter(|t| t.property_id(self.editor.read(cx)).is_some())
                    .cloned()
                else {
                    return;
                };
                let file = dialog
                    .set_title(t!("text_placement.title").to_string())
                    .add_filter(t!("text_placement.text_files").to_string(), &["txt"])
                    .pick_file();
                self.start_import(
                    layer,
                    file,
                    move |path| {
                        std::fs::read_to_string(path)
                            .map(|text| Batch::Text { target, text })
                            .map_err(|error| error.to_string())
                    },
                    window,
                    cx,
                );
            }
        }
    }

    fn start_import(
        &mut self,
        layer: LayerId,
        selection: impl Future<Output = Option<rfd::FileHandle>> + 'static,
        read: impl FnOnce(&std::path::Path) -> Result<Batch, String> + Send + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let scope = self.scope;
        let operation = self.session.begin_operation(cx, ProjectActivity::Import);
        let task = cx.spawn_in(window, async move |panel, cx| {
            let result = if let Some(file) = selection.await {
                let path = file.path().to_owned();
                Some(cx.background_spawn(async move { read(&path) }).await)
            } else {
                None
            };
            let _ = panel.update_in(cx, |panel, _, cx| {
                panel.finish_import(operation, scope, layer, result, cx)
            });
        });
        self.import_task = Some((operation, task));
        self.error = None;
        cx.notify();
    }

    fn finish_import(
        &mut self,
        operation: ProjectOperation,
        scope: SceneScope,
        layer: LayerId,
        result: Option<Result<Batch, String>>,
        cx: &mut Context<Self>,
    ) {
        if self
            .import_task
            .as_ref()
            .is_none_or(|(pending, _)| *pending != operation)
        {
            return;
        }
        self.import_task = None;
        cx.notify();
        if !self.session.finish_operation(cx, operation)
            || self.layer != Some(layer)
            || SceneScope::read(&self.session, &self.editor, cx) != scope
        {
            return;
        }
        let Some(result) = result else {
            return;
        };
        if let Err(error) = result.and_then(|batch| self.insert_batch(layer, batch, cx)) {
            match &self.source {
                Source::Audio => {
                    self.error = Some(t!("audio_placement.read_failed", error = error).to_string())
                }
                Source::Text { notifications, .. } => {
                    notifications.update(cx, |notifications, cx| {
                        notifications.push(
                            t!("text_placement.read_failed", error = error).to_string(),
                            cx,
                        );
                    })
                }
            }
        }
    }

    fn insert_batch(
        &mut self,
        layer: LayerId,
        batch: Batch,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let first = self.editor.update(cx, |editor, cx| {
            let ids = batch.insert(editor, layer, cx)?;
            let first = ids.first().copied();
            if let Some(id) = first {
                editor.select(id);
                cx.notify();
            }
            Ok::<_, String>(first)
        })?;
        if let Some(id) = first {
            self.stamp = None;
            let index = self
                .rows(cx)
                .iter()
                .position(|row| row.address.item_id() == id)
                .unwrap_or(0);
            self.scroll.scroll_to_item(index);
        }
        Ok(())
    }
}

impl Batch {
    fn insert(
        self,
        editor: &mut TimelineEditor,
        layer: LayerId,
        cx: &App,
    ) -> Result<Vec<ItemId>, String> {
        let start = editor.layer_end(layer).max(editor.playhead());
        match self {
            Batch::Audio(files) => {
                let imports = files
                    .into_iter()
                    .map(|file| {
                        let overrides = import_defaults(&file, cx);
                        (file, overrides)
                    })
                    .collect();
                editor.import_items(layer, start, imports)
            }
            Batch::Text { target, text } => {
                let property = target
                    .property_id(editor)
                    .ok_or_else(|| t!("text_placement.target_unavailable").to_string())?;
                let defaults = target.property_overrides(cx);
                let duration = editor
                    .frame_rate()
                    .duration_in_frames(Time::new(3.).unwrap());
                let mut start = start;
                let mut items = Vec::new();
                for line in text
                    .trim_start_matches('\u{feff}')
                    .lines()
                    .filter(|line| !line.trim().is_empty())
                {
                    let mut overrides = defaults.clone();
                    overrides.push(PropertyOverride::new(
                        property.to_owned(),
                        vec![vec![ScalarValue::String(line.to_owned())]],
                    ));
                    items.push(ItemCreation {
                        start,
                        duration: Some(duration),
                        overrides,
                    });
                    start = start
                        .checked_add(duration)
                        .ok_or_else(|| TimelineEditError::PlacementUnavailable.to_string())?;
                }
                if items.is_empty() {
                    return Err(t!("text_placement.empty").to_string());
                }
                editor.add_items(layer, &target.source, items)
            }
        }
        .map_err(|error| error.to_string())
    }
}

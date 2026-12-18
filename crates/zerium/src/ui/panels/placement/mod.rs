//! Layer placement for audio files and editable text. Each panel retains its own
//! selection, import, and scroll position when the workspace switches panes.
mod editing;
mod import;
mod render;
mod target;
mod text;

use std::path::PathBuf;

use gpui::{
    App, Context, Entity, FocusHandle, ScrollHandle, Subscription, Task, Window, prelude::*,
};
use zerium_core::{
    project::{ItemId, LayerId, ScalarAddress, TimelineEditor, TimelineItem},
    property::ScalarValue,
    time::Frame,
};

use self::target::TextTarget;
use crate::{
    app::{
        actions::PlacementKind,
        project::{
            ProjectOperation, ProjectSession, ProjectSessionEntityExt as _,
            TimelineEditorEntityExt as _, import::audio_source,
        },
        transport::TransportController,
    },
    ui::{panels::SceneScope, workspace::notifications::UiNotifications},
};

enum Source {
    Audio,
    Text {
        target: Option<TextTarget>,
        notifications: Entity<UiNotifications>,
    },
}

struct Row {
    address: ScalarAddress,
    selected: bool,
    start: Frame,
    end: Frame,
    value: RowValue,
}

enum RowValue {
    Audio(PathBuf),
    Text { text: String, bound: bool },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stamp {
    Start,
    End,
    Done,
}

pub(in crate::ui) struct PlacementPanel {
    source: Source,
    editor: Entity<TimelineEditor>,
    transport: Entity<TransportController>,
    session: Entity<ProjectSession>,
    scope: SceneScope,
    layer: Option<LayerId>,
    stamp: Option<(ItemId, Stamp)>,
    import_task: Option<(ProjectOperation, Task<()>)>,
    error: Option<String>,
    focus: FocusHandle,
    scroll: ScrollHandle,
    _subscriptions: [Subscription; 2],
}

impl PlacementPanel {
    pub(in crate::ui) fn new(
        kind: PlacementKind,
        editor: Entity<TimelineEditor>,
        transport: Entity<TransportController>,
        session: Entity<ProjectSession>,
        notifications: Entity<UiNotifications>,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscriptions = [
            cx.observe(&editor, |this, _, cx| {
                this.sync_scope(cx);
                cx.notify();
            }),
            cx.observe(&session, |this, _, cx| {
                this.sync_scope(cx);
                cx.notify();
            }),
        ];
        let source = match kind {
            PlacementKind::Audio => Source::Audio,
            PlacementKind::Text => Source::Text {
                target: TextTarget::first(editor.read(cx)),
                notifications,
            },
        };
        Self {
            source,
            scope: SceneScope::read(&session, &editor, cx),
            editor,
            transport,
            session,
            layer: None,
            stamp: None,
            import_task: None,
            error: None,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            _subscriptions: subscriptions,
        }
    }

    fn sync_scope(&mut self, cx: &mut App) {
        if self.scope.sync(&self.session, &self.editor, cx) {
            self.layer = None;
            if let Source::Text { target, .. } = &mut self.source {
                *target = TextTarget::first(self.editor.read(cx));
            }
            self.reset_rows(cx);
        }
    }

    fn reset_rows(&mut self, cx: &mut App) {
        if let Some((operation, _)) = self.import_task.take() {
            self.session.finish_operation(cx, operation);
        }
        self.stamp = None;
        self.error = None;
        self.scroll.scroll_to_item(0);
    }

    pub(in crate::ui) fn open_layer(&mut self, layer: LayerId, cx: &mut Context<Self>) {
        self.sync_scope(cx);
        let mut changed = self.layer != Some(layer);
        if let Source::Text { target, .. } = &mut self.source {
            let editor = self.editor.read(cx);
            let items = editor.items_on_layer(layer);
            let present = |target: &TextTarget| items.iter().any(|item| target.matches(item));
            if !target
                .as_ref()
                .is_some_and(|target| target.property_id(editor).is_some() && present(target))
                && let Some((next, _)) = TextTarget::available(editor)
                    .into_iter()
                    .find(|(target, _)| present(target))
            {
                *target = Some(next);
                changed = true;
            }
        }
        self.layer = Some(layer);
        if changed {
            self.reset_rows(cx);
        }
        self.error = None;
        cx.notify();
    }

    fn rows(&self, cx: &App) -> Vec<Row> {
        let Some(layer) = self.layer else {
            return Vec::new();
        };
        let editor = self.editor.read(cx);
        let items = editor.items_on_layer(layer);
        match &self.source {
            Source::Audio => items
                .into_iter()
                .filter_map(|item| {
                    let source = audio_source(item.schema()?)?;
                    let address = ScalarAddress::single(item.id(), None, source.file);
                    let value = editor.property_value_at(&address, editor.playhead_time())?;
                    let path = value.as_file()?.to_owned();
                    Some(Row::new(editor, item, address, RowValue::Audio(path)))
                })
                .collect(),
            Source::Text { target, .. } => {
                let Some(target) = target else {
                    return Vec::new();
                };
                let Some(property) = target.property_id(editor) else {
                    return Vec::new();
                };
                items
                    .into_iter()
                    .filter(|item| target.matches(item))
                    .filter_map(|item| {
                        let address = ScalarAddress::single(item.id(), None, property);
                        let ScalarValue::String(text) =
                            editor.property_value_at(&address, editor.playhead_time())?
                        else {
                            return None;
                        };
                        let bound = editor.binding_for(&address).is_some();
                        Some(Row::new(
                            editor,
                            item,
                            address,
                            RowValue::Text { text, bound },
                        ))
                    })
                    .collect()
            }
        }
    }

    fn current_stamp(&self, rows: &[Row]) -> Option<(usize, Stamp)> {
        let index = rows.iter().position(|row| row.selected).unwrap_or(0);
        let id = rows.get(index)?.address.item_id();
        let stamp = match self.stamp {
            Some((item, stamp)) if item == id => stamp,
            _ => Stamp::Start,
        };
        Some((index, stamp))
    }

    pub(in crate::ui) fn can_stamp(&self, cx: &App) -> bool {
        matches!(
            self.current_stamp(&self.rows(cx)),
            Some((_, Stamp::Start | Stamp::End))
        )
    }

    fn select_row(&mut self, id: ItemId, cx: &mut Context<Self>) {
        let Some(row) = self
            .rows(cx)
            .into_iter()
            .find(|row| row.address.item_id() == id)
        else {
            return;
        };
        self.stamp = None;
        self.editor
            .update_if_changed(cx, |editor| editor.select(id));
        self.transport
            .update(cx, |transport, cx| transport.set_playhead(row.start, cx));
        self.error = None;
        cx.notify();
    }
}

impl Row {
    fn new(
        editor: &TimelineEditor,
        item: &TimelineItem,
        address: ScalarAddress,
        value: RowValue,
    ) -> Self {
        Self {
            address,
            selected: editor.is_item_selected(item.id()),
            start: item.start(),
            end: item.end_exclusive(),
            value,
        }
    }
}

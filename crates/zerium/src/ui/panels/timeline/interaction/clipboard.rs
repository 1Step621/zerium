use gpui::{App, ClipboardFormat, ClipboardItem, Context, Window};
use rust_i18n::t;
use zerium_core::{
    project::{
        LayerId, TimelineEditor, TimelineItem,
        persistence::{ProjectError, decode_timeline_clipboard, encode_timeline_clipboard},
    },
    time::Frame,
};

use crate::{app::project::TimelineEditorEntityExt as _, ui::panels::timeline::Timeline};

const TIMELINE_CLIPBOARD_FORMAT: ClipboardFormat = ClipboardFormat {
    mime_type: "application/x-zerium-timeline-items",
    macos_uti: "dev.1step621.zerium.timeline-items",
};

impl Timeline {
    pub(crate) fn can_copy_items(&self, cx: &App) -> bool {
        !self.editor.read(cx).selected_item_ids().is_empty()
    }

    pub(crate) fn can_paste_items(&self, cx: &App) -> bool {
        self.clipboard_data(cx).is_ok()
    }

    pub(crate) fn copy_selected_items(&mut self, cx: &mut Context<Self>) -> bool {
        let (item_count, data) = {
            let editor = self.editor.read(cx);
            let selected = editor.selected_item_ids();
            if selected.is_empty() {
                return false;
            }
            let data = match encode_timeline_clipboard(&selected, editor) {
                Ok(data) => data,
                Err(error) => {
                    log::warn!("Could not encode timeline clipboard data: {error}");
                    return false;
                }
            };
            (selected.len(), data)
        };
        cx.write_to_clipboard(
            ClipboardItem::new_string(t!("clipboard.item_count", count = item_count).to_string())
                .with_custom(TIMELINE_CLIPBOARD_FORMAT, data.into_bytes()),
        );
        true
    }

    pub(crate) fn cut_selected_items(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.copy_selected_items(cx) {
            return false;
        }
        self.stop_playback(cx);
        self.editor.update_if_changed(cx, |editor| {
            let ids = editor.selected_item_ids();
            editor.remove_items(&ids)
        })
    }

    fn clipboard_data(&self, cx: &App) -> Result<Vec<(LayerId, TimelineItem)>, ProjectError> {
        let item = cx
            .read_from_clipboard_with_formats(&[TIMELINE_CLIPBOARD_FORMAT])
            .ok_or_else(|| {
                ProjectError::InvalidData("Clipboard is empty or could not be read".into())
            })?;
        let data = item.custom(TIMELINE_CLIPBOARD_FORMAT).ok_or_else(|| {
            ProjectError::InvalidData("Clipboard does not contain timeline items".into())
        })?;
        let source = std::str::from_utf8(data).map_err(|error| {
            ProjectError::InvalidData(format!(
                "Timeline clipboard data is not valid UTF-8: {error}"
            ))
        })?;
        decode_timeline_clipboard(source, self.editor.read(cx))
    }

    pub(crate) fn paste_items(&mut self, window: &Window, cx: &mut Context<Self>) -> bool {
        let layer = self
            .cursor_layer_at(window)
            .or(self.cursor_layer)
            .or_else(|| selected_items_layer(self.editor.read(cx)));
        let target = layer.map(|layer| (layer, self.editor.read(cx).playhead()));
        self.paste_items_at(target, cx)
    }

    fn cursor_layer_at(&self, window: &Window) -> Option<LayerId> {
        let scroll = crate::ui::panels::timeline::layer_scroll_base(&self.layer_scroll);
        let bounds = scroll.bounds();
        let position = window.mouse_position();
        if !bounds.contains(&position) {
            return None;
        }
        let offset_y = f32::from(scroll.offset().y);
        let content_y = f32::from(position.y - bounds.origin.y) - offset_y;
        (content_y >= 0.).then(|| self.layer_at_content_y(content_y))
    }

    pub(crate) fn paste_items_at(
        &mut self,
        target: Option<(LayerId, Frame)>,
        cx: &mut Context<Self>,
    ) -> bool {
        let clipboard = match self.clipboard_data(cx) {
            Ok(clipboard) => clipboard,
            Err(error) => {
                log::warn!("Could not paste timeline items: {error}");
                return false;
            }
        };
        let default_layer = clipboard
            .iter()
            .map(|(layer, _)| *layer)
            .min_by_key(|layer| layer.get())
            .unwrap_or_else(|| LayerId::new(0));
        let (target_layer, target_start) = target.unwrap_or_else(|| {
            let editor = self.editor.read(cx);
            (default_layer, editor.playhead())
        });
        self.stop_playback(cx);
        self.editor.update(cx, |editor, cx| {
            let pasted = editor.paste_items(&clipboard, target_layer, target_start);
            if pasted.is_some() {
                cx.notify();
            }
            pasted.is_some()
        })
    }
}

/// A selection supplies a placement layer only when all its items agree.
pub(crate) fn selected_items_layer(editor: &TimelineEditor) -> Option<LayerId> {
    let mut layers = editor
        .selected_item_ids()
        .into_iter()
        .filter_map(|id| editor.item_layer(id));
    let layer = layers.next()?;
    layers.all(|candidate| candidate == layer).then_some(layer)
}

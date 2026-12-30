//! Timeline clipboard encoding using the same checked item representation as project files.
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::{
    project::{
        ItemId, LayerId, TimelineDocument, TimelineEditor, TimelineItem,
        persistence::{
            FORMAT_VERSION, ProjectError,
            items::{ItemLoader, ProjectItem, capture_items},
        },
    },
    time::FrameRate,
};

const TIMELINE_CLIPBOARD_FORMAT: &str = "zerium/timeline-items";

pub fn encode_timeline_clipboard(
    ids: &[ItemId],
    editor: &TimelineEditor,
) -> Result<String, ProjectError> {
    let mut items = ids
        .iter()
        .map(|&id| {
            editor.item_layer(id).zip(editor.item(id)).ok_or_else(|| {
                ProjectError::InvalidData(format!("Clipboard item {id} was not found"))
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    items.sort_unstable_by_key(|(layer, item)| (layer.get(), item.start(), item.id()));
    let file = TimelineClipboardFile {
        format: TIMELINE_CLIPBOARD_FORMAT.to_owned(),
        format_version: FORMAT_VERSION,
        frame_rate: [
            editor.frame_rate().numerator(),
            editor.frame_rate().denominator(),
        ],
        items: capture_items(items, Path::new("")),
    };
    serde_json::to_string(&file).map_err(|error| ProjectError::Encode {
        message: format!("Failed to serialize clipboard data: {error}"),
        source: error,
    })
}

pub fn decode_timeline_clipboard(
    source: &str,
    editor: &TimelineEditor,
) -> Result<Vec<(LayerId, TimelineItem)>, ProjectError> {
    let file: TimelineClipboardFile = serde_json::from_str(source).map_err(invalid_clipboard)?;
    if file.format != TIMELINE_CLIPBOARD_FORMAT || file.format_version != FORMAT_VERSION {
        return Err(ProjectError::UnsupportedFormat(
            "Unsupported clipboard format".into(),
        ));
    }
    let [numerator, denominator] = file.frame_rate;
    let source_rate = FrameRate::new(numerator, denominator)
        .ok_or_else(|| ProjectError::InvalidData("Invalid clipboard frame rate".into()))?;
    let mut loader = ItemLoader::default();
    loader.schemas = editor
        .scenes()
        .into_iter()
        .map(|scene| {
            (
                scene.id(),
                scene
                    .argument_schemas()
                    .into_iter()
                    .cloned()
                    .collect::<Vec<_>>(),
            )
        })
        .collect();
    let items = loader.load(
        file.items,
        Path::new(""),
        editor.plugin_registry(),
        source_rate,
    )?;
    if source_rate == editor.frame_rate() {
        return Ok(items);
    }
    TimelineDocument::retime_items(
        items.iter().map(|(layer, item)| (*layer, item)),
        source_rate,
        editor.frame_rate(),
    )
    .map_err(ProjectError::Settings)
}

fn invalid_clipboard(source: serde_json::Error) -> ProjectError {
    ProjectError::InvalidFormat {
        message: format!("Invalid clipboard data format: {source}"),
        source,
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct TimelineClipboardFile {
    format: String,
    format_version: u32,
    frame_rate: [u32; 2],
    items: Vec<ProjectItem>,
}

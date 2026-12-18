//! Timeline clipboard encoding using the same checked item representation as project files.
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

use serde::{Deserialize, Serialize};

use crate::{
    project::{
        ItemId, LayerId, TimelineDocument, TimelineEditor, TimelineItem,
        persistence::{
            ProjectError,
            items::{ProjectItem, capture_items, load_items},
            migration,
        },
    },
    time::FrameRate,
};

pub(super) const TIMELINE_CLIPBOARD_FORMAT: &str = "zerium/timeline-items/v11";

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
    let scene_schemas = editor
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
        .collect::<HashMap<_, _>>();
    let file: TimelineClipboardFile =
        migration::clipboard(source, editor.plugin_registry(), &scene_schemas)?
            .deserialize()
            .map_err(invalid_clipboard)?;
    let [numerator, denominator] = file.frame_rate;
    let source_rate = FrameRate::new(numerator, denominator)
        .ok_or_else(|| ProjectError::InvalidData("Invalid clipboard frame rate".into()))?;
    let mut item_ids = HashSet::new();
    let mut effect_ids = HashSet::new();
    let items = load_items(
        file.items,
        Path::new(""),
        &scene_schemas,
        &mut item_ids,
        &mut effect_ids,
        editor.plugin_registry(),
        source_rate,
    )?;
    if source_rate == editor.frame_rate() {
        return Ok(items);
    }
    let retimed = TimelineDocument::from_items(source_rate, items, [])
        .retimed(editor.frame_rate())
        .map_err(ProjectError::Settings)?;
    Ok(retimed.source_items())
}

pub(super) fn invalid_clipboard(source: serde_json::Error) -> ProjectError {
    ProjectError::InvalidFormat {
        message: format!("Invalid clipboard data format: {source}"),
        source,
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct TimelineClipboardFile {
    format: String,
    frame_rate: [u32; 2],
    items: Vec<ProjectItem>,
}

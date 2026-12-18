//! Display labels shared by the timeline and property inspector.
use zerium_core::{
    project::{TimelineEditor, TimelineItem},
    property::ScalarValue,
};

pub(crate) fn item_label(editor: &TimelineEditor, item: &TimelineItem) -> Option<String> {
    match item.scene_id() {
        Some(id) => editor.scene(id).map(|scene| scene.name().to_owned()),
        None => intrinsic_label(item),
    }
}

const MAX_ITEM_LABEL_CHARS: usize = 40;

fn concise_label(value: &str) -> Option<String> {
    let first_line = value.lines().map(str::trim).find(|line| !line.is_empty())?;
    let normalized = first_line.split_whitespace().collect::<Vec<_>>().join(" ");
    if normalized.chars().count() <= MAX_ITEM_LABEL_CHARS {
        return Some(normalized);
    }

    let mut shortened = normalized
        .chars()
        .take(MAX_ITEM_LABEL_CHARS - 1)
        .collect::<String>();
    shortened.push('…');
    Some(shortened)
}

fn intrinsic_label(item: &TimelineItem) -> Option<String> {
    let schema = item.schema()?;
    let label = schema
        .label_property()
        .and_then(|property| item.authored_initial_value(property.id()))
        .and_then(|value| match value {
            ScalarValue::String(value) => concise_label(value),
            ScalarValue::File(Some(path)) => path.file_stem()?.to_str().and_then(concise_label),
            _ => None,
        });

    Some(label.unwrap_or_else(|| schema.label().to_owned()))
}

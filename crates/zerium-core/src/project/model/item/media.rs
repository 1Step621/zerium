//! Initialize an item's authored properties from imported media.
use std::sync::Arc;

use crate::{
    media::{ImportedFile, MediaKind},
    plugin::ItemSchema,
    project::{
        ItemCreation, PropertyOverride, TimelineEditError,
        model::{item::TimelineItem, properties::PropertyValues},
    },
    property::{PropertyCoord, ScalarValue},
    time::{Frame, FrameRate},
};

/// The authored size of an item, in its schema's own units.
fn size_values(properties: &PropertyValues, schema: &ItemSchema) -> Option<[f32; 2]> {
    let property = schema.size_property()?;
    let component = |component_index| {
        let coord = PropertyCoord::new(0, component_index);
        properties
            .get(property.id(), coord)?
            .initial_value()
            .as_f32()
    };
    Some([component(0)?, component(1)?])
}

// Imported dimensions are a hint. Keep the schema defaults if either axis is invalid.
fn set_size_values(properties: &mut PropertyValues, schema: &ItemSchema, size: [f32; 2]) {
    if let Some(property) = schema.size_property() {
        let _ = properties.set_constants([0, 1].map(|index| {
            (
                property,
                PropertyCoord::new(0, index),
                ScalarValue::F32(size[index]),
            )
        }));
    }
}

impl TimelineItem {
    pub(crate) fn from_file(
        schema: Arc<ItemSchema>,
        imported: &ImportedFile,
        start: Frame,
        overrides: Vec<PropertyOverride>,
        rate: FrameRate,
    ) -> Result<Self, TimelineEditError> {
        if schema.id() != imported.source_id {
            return Err(TimelineEditError::IncompatibleMedia);
        }
        let initial = ItemCreation {
            start,
            duration: None,
            overrides,
        };
        let mut item = Self::plugin(&imported.plugin_id, schema.clone(), initial, rate)?;
        let property = schema
            .file_property(&imported.property_id)
            .ok_or(TimelineEditError::IncompatibleMedia)?;
        item.properties.set_constant(
            property,
            PropertyCoord::SINGLE,
            ScalarValue::File(Some(imported.file.path.clone())),
        )?;

        let primary = schema.playback().map(|playback| &playback.source);
        let assets = schema
            .media_sources()
            .into_iter()
            .filter(|source| source.file == imported.property_id)
            .filter(|source| primary.is_none_or(|primary| primary == &source.input))
            .filter_map(|source| {
                let mut asset = imported.file.asset(source.reader, source.input.target())?;
                source.apply_frame_rate(&mut asset, |property| {
                    item.authored_initial_value(property)?.as_f32()
                })?;
                Some(asset)
            })
            .collect::<Vec<_>>();
        let bounds = size_values(&item.properties, &schema);

        let source_duration = assets.iter().find_map(|asset| match asset.kind {
            MediaKind::Video { .. } | MediaKind::Audio { .. } | MediaKind::ImageSequence { .. } => {
                Some(asset.duration)
            }
            _ => None,
        });
        if let (Some(playback), Some(duration)) = (schema.playback(), source_duration) {
            item.properties.set_constant(
                schema
                    .property(&playback.source_start)
                    .expect("playback property"),
                PropertyCoord::SINGLE,
                ScalarValue::F32(0.),
            )?;
            let speed = item.source_mapping().expect("validated playback").speed();
            item.duration = rate.duration_in_frames(duration / speed);
        }

        let dimensions = assets.iter().find_map(|asset| asset.kind.dimensions());
        if let (Some(size), Some(bounds)) = (dimensions, bounds) {
            let [width, height] = size.map(|value| value as f32);
            let scale = (bounds[0] / width).min(bounds[1] / height);
            set_size_values(
                &mut item.properties,
                &schema,
                [width * scale, height * scale],
            );
        }
        Ok(item)
    }
}

//! Save and load the current grouped property representation.
use std::{collections::BTreeMap, fmt, path::Path};

use serde::{
    Deserialize, Deserializer, Serialize,
    de::{MapAccess, Visitor, value::MapAccessDeserializer},
};

use crate::{
    project::{
        EffectInstanceId, ItemId, Scalar, TimelineItem,
        model::properties::PropertyValues,
        persistence::{ProjectError, make_relative, resolve_path},
    },
    property::{PropertyError, PropertySchema},
    time::Frame,
};

pub(super) type StoredOwner = BTreeMap<String, Vec<Vec<Scalar>>>;

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct StoredProperties {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) item: StoredOwner,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) effects: BTreeMap<EffectInstanceId, StoredOwner>,
}

impl StoredProperties {
    // Serde also accepts sequences for structs. Property groups are objects only.
    pub(super) fn deserialize_object<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Self, D::Error> {
        struct Object;

        impl<'de> Visitor<'de> for Object {
            type Value = StoredProperties;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("an object of property groups")
            }

            fn visit_map<M: MapAccess<'de>>(self, map: M) -> Result<Self::Value, M::Error> {
                StoredProperties::deserialize(MapAccessDeserializer::new(map))
            }
        }

        deserializer.deserialize_map(Object)
    }

    pub(super) fn capture(item: &TimelineItem, path: &Path) -> Self {
        let capture_owner = |values: &PropertyValues| -> StoredOwner {
            values
                .iter()
                .map(|(id, property)| {
                    let mut elements = property.elements().to_vec();
                    for scalar in elements.iter_mut().flatten() {
                        map_files(scalar, |value| make_relative(value, path));
                    }
                    (id.to_string(), elements)
                })
                .collect()
        };
        Self {
            item: capture_owner(item.properties()),
            effects: item
                .effects()
                .iter()
                .filter_map(|effect| {
                    let owner = capture_owner(effect.properties());
                    (!owner.is_empty()).then_some((effect.id(), owner))
                })
                .collect(),
        }
    }
}

pub(crate) fn restore_owner(
    mut owner: StoredOwner,
    item: ItemId,
    effect: Option<EffectInstanceId>,
    schemas: &[PropertySchema],
    duration: Frame,
    path: &Path,
) -> Result<PropertyValues, ProjectError> {
    let mut properties = PropertyValues::default();
    for schema in schemas {
        let id = schema.id();
        let Some(mut elements) = owner.remove(id) else {
            properties.insert_defaults(schema);
            continue;
        };
        for scalar in elements.iter_mut().flatten() {
            map_files(scalar, |value| resolve_path(value, path));
        }
        properties
            .restore(schema, elements, duration)
            .map_err(|source| property_error(item, effect, source))?;
    }
    if let Some((id, _)) = owner.first_key_value() {
        return Err(unknown(item, effect, id));
    }
    Ok(properties)
}

fn map_files(scalar: &mut Scalar, mut map: impl FnMut(&Path) -> std::path::PathBuf) {
    if let Scalar::Constant(value)
    | Scalar::Bound {
        fallback: value, ..
    } = scalar
    {
        value.map_file_paths(&mut |path| map(path));
    }
}

pub(super) fn invalid(item: ItemId, effect: Option<EffectInstanceId>, id: &str) -> ProjectError {
    property_error(
        item,
        effect,
        PropertyError::InvalidValue {
            property_id: id.to_owned(),
        },
    )
}

pub(super) fn unknown(item: ItemId, effect: Option<EffectInstanceId>, id: &str) -> ProjectError {
    property_error(
        item,
        effect,
        PropertyError::UnknownProperty {
            property_id: id.to_owned(),
        },
    )
}

pub(super) fn property_error(
    item: ItemId,
    effect: Option<EffectInstanceId>,
    source: PropertyError,
) -> ProjectError {
    ProjectError::Property {
        owner: match effect {
            Some(id) => format!("Effect {id}"),
            None => format!("Item {item}"),
        },
        source,
    }
}

//! Authored values owned by an item or effect.
mod address;
pub(crate) mod contract;
mod scalar;

use std::{collections::BTreeMap, sync::Arc};

use crate::{
    plugin::TextureInput,
    project::animation::ScalarTrack,
    property::{PropertyCoord, PropertyError, PropertySchema, ScalarSchema, ScalarValue},
    time::{Frame, FrameRate},
};

pub use address::{ArrayEdit, PropertyAddress, ScalarAddress};
pub(crate) use scalar::Scalar;

pub(crate) type Element<T = Scalar> = Vec<T>;

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Property<T = Scalar> {
    Single(Element<T>),
    Array(Vec<Element<T>>),
}

impl<T> Property<T> {
    pub(crate) fn elements(&self) -> &[Element<T>] {
        match self {
            Self::Single(element) => std::slice::from_ref(element),
            Self::Array(elements) => elements,
        }
    }

    fn elements_mut(&mut self) -> &mut [Element<T>] {
        match self {
            Self::Single(element) => std::slice::from_mut(element),
            Self::Array(elements) => elements,
        }
    }

    pub(crate) fn array_len(&self) -> Option<usize> {
        match self {
            Self::Single(_) => None,
            Self::Array(elements) => Some(elements.len()),
        }
    }

    pub(crate) fn single_component(&self) -> Option<&T> {
        match self {
            Self::Single(element) => match element.as_slice() {
                [value] => Some(value),
                _ => None,
            },
            Self::Array(_) => None,
        }
    }

    pub(crate) fn get(&self, coord: PropertyCoord) -> Option<&T> {
        self.elements()
            .get(coord.element_index)?
            .get(coord.component_index)
    }

    fn get_mut(&mut self, coord: PropertyCoord) -> Option<&mut T> {
        self.elements_mut()
            .get_mut(coord.element_index)?
            .get_mut(coord.component_index)
    }

    pub(crate) fn scalars(&self) -> impl Iterator<Item = (PropertyCoord, &T)> {
        self.elements()
            .iter()
            .enumerate()
            .flat_map(|(element, values)| {
                values
                    .iter()
                    .enumerate()
                    .map(move |(component, value)| (PropertyCoord::new(element, component), value))
            })
    }

    pub(crate) fn map<U>(&self, mut evaluate: impl FnMut(PropertyCoord, &T) -> U) -> Property<U> {
        let mut element = |index, values: &[T]| {
            values
                .iter()
                .enumerate()
                .map(|(component, value)| evaluate(PropertyCoord::new(index, component), value))
                .collect()
        };
        match self {
            Self::Single(values) => Property::Single(element(0, values)),
            Self::Array(elements) => Property::Array(
                elements
                    .iter()
                    .enumerate()
                    .map(|(index, values)| element(index, values))
                    .collect(),
            ),
        }
    }
}

impl Property {
    fn has_animation(&self) -> bool {
        self.elements()
            .iter()
            .flatten()
            .any(|scalar| scalar.track().is_some())
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct PropertyValues(BTreeMap<Arc<str>, Arc<Property>>);

/// Replace a property's creation defaults with a complete list of elements.
#[derive(Clone, Debug)]
pub struct PropertyOverride {
    property_id: String,
    elements: Vec<Vec<ScalarValue>>,
    optional: bool,
}

impl PropertyOverride {
    pub fn new(property_id: String, elements: Vec<Vec<ScalarValue>>) -> Self {
        Self {
            property_id,
            elements,
            optional: false,
        }
    }

    /// Ignore saved defaults that no longer match the current schema.
    pub fn from_saved_elements(property_id: String, elements: Vec<Vec<ScalarValue>>) -> Self {
        Self {
            optional: true,
            ..Self::new(property_id, elements)
        }
    }
}

impl PropertyValues {
    pub(super) fn for_plugin(
        schemas: &[PropertySchema],
        inputs: &[TextureInput],
        rate: FrameRate,
        overrides: Vec<PropertyOverride>,
    ) -> Result<Self, PropertyError> {
        let mut initial = crate::plugin::creation_frame_rates(inputs, schemas, rate);
        initial.extend(overrides);
        Self::new(schemas.iter().collect(), initial)
    }

    pub(crate) fn new(
        schemas: Vec<&PropertySchema>,
        overrides: Vec<PropertyOverride>,
    ) -> Result<Self, PropertyError> {
        let mut values = Self::default();
        for schema in &schemas {
            values.insert_defaults(schema);
        }
        for entry in overrides {
            let optional = entry.optional;
            if let Err(error) = values.apply_override(&schemas, entry)
                && !optional
            {
                return Err(error);
            }
        }
        Ok(values)
    }

    fn apply_override(
        &mut self,
        schemas: &[&PropertySchema],
        entry: PropertyOverride,
    ) -> Result<(), PropertyError> {
        let schema = schemas
            .iter()
            .find(|schema| schema.id() == entry.property_id)
            .ok_or(PropertyError::UnknownProperty {
                property_id: entry.property_id,
            })?;
        schema.validate_elements(&entry.elements, ScalarSchema::accepts)?;
        let elements = entry
            .elements
            .into_iter()
            .map(|element| element.into_iter().map(Scalar::Constant).collect())
            .collect();
        self.insert_validated(schema, elements);
        Ok(())
    }

    fn default_element(schema: &PropertySchema) -> Element {
        schema
            .components()
            .iter()
            .map(|scalar| Scalar::Constant(scalar.default_value()))
            .collect()
    }

    pub(crate) fn insert_defaults(&mut self, schema: &PropertySchema) {
        let property = match schema.initial_array() {
            Some(elements) => Property::Array(
                elements
                    .iter()
                    .map(|element| element.iter().cloned().map(Scalar::Constant).collect())
                    .collect(),
            ),
            None => Property::Single(Self::default_element(schema)),
        };
        self.0.insert(Arc::from(schema.id()), Arc::new(property));
    }

    pub(crate) fn restore(
        &mut self,
        schema: &PropertySchema,
        elements: Vec<Element>,
        duration: Frame,
    ) -> Result<(), PropertyError> {
        schema.validate_elements(&elements, |contract, scalar| {
            scalar.is_valid_for(contract, duration)
        })?;
        self.insert_validated(schema, elements);
        Ok(())
    }

    fn insert_validated(&mut self, schema: &PropertySchema, mut elements: Vec<Element>) {
        let property = if schema.array_bounds().is_some() {
            Property::Array(elements)
        } else {
            Property::Single(elements.pop().expect("non-array property has one element"))
        };
        self.0.insert(Arc::from(schema.id()), Arc::new(property));
    }

    /// A grouped scene forwards each argument to the variable with the same ID.
    pub(crate) fn forwarded_arguments(schemas: &[&PropertySchema]) -> Option<Self> {
        let mut values = Self::default();
        for schema in schemas {
            values.insert_defaults(schema);
            values
                .get_mut(schema.id(), PropertyCoord::SINGLE)?
                .bind(schema.id())
                .ok()?;
        }
        Some(values)
    }

    pub(super) fn remove(&mut self, id: &str) {
        self.0.remove(id);
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (&Arc<str>, &Property)> {
        self.0.iter().map(|(id, property)| (id, property.as_ref()))
    }

    pub(crate) fn property(&self, id: &str) -> Option<&Property> {
        self.0.get(id).map(Arc::as_ref)
    }

    pub(crate) fn get(&self, id: &str, coord: PropertyCoord) -> Option<&Scalar> {
        self.0.get(id)?.get(coord)
    }

    pub(super) fn get_mut(&mut self, id: &str, coord: PropertyCoord) -> Option<&mut Scalar> {
        Arc::make_mut(self.0.get_mut(id)?).get_mut(coord)
    }

    pub(super) fn set_constant(
        &mut self,
        schema: &PropertySchema,
        coord: PropertyCoord,
        value: ScalarValue,
    ) -> Result<(), PropertyError> {
        self.set_constants([(schema, coord, value)])
    }

    /// Validate the complete change before writing any component.
    pub(super) fn set_constants<const N: usize>(
        &mut self,
        changes: [(&PropertySchema, PropertyCoord, ScalarValue); N],
    ) -> Result<(), PropertyError> {
        for &(schema, coord, ref value) in &changes {
            let id = schema.id();
            let Some((contract, scalar)) = schema.scalar(coord).zip(self.get(id, coord)) else {
                return Err(PropertyError::InvalidCoordinate {
                    property_id: id.into(),
                    coord,
                });
            };
            if !matches!(scalar, Scalar::Constant(_)) {
                return Err(PropertyError::NotConstant {
                    property_id: id.into(),
                    coord,
                });
            }
            if !contract.accepts(value) {
                return Err(schema.invalid_value());
            }
        }
        for (schema, coord, value) in changes {
            *self
                .get_mut(schema.id(), coord)
                .expect("validated component") = Scalar::Constant(value);
        }
        Ok(())
    }

    pub(super) fn edit_array(
        &mut self,
        schema: &PropertySchema,
        edit: ArrayEdit,
    ) -> Result<(), PropertyError> {
        let invalid = || PropertyError::InvalidArrayEdit {
            property_id: schema.id().into(),
        };
        let bounds = schema.array_bounds().ok_or_else(invalid)?;
        let property = self.0.get_mut(schema.id()).ok_or_else(invalid)?;
        let Property::Array(elements) = Arc::make_mut(property) else {
            return Err(invalid());
        };
        let len = elements.len();
        match edit {
            ArrayEdit::Push if len < *bounds.end() => {
                elements.push(Self::default_element(schema));
            }
            ArrayEdit::Remove(index) if index < len && len > *bounds.start() => {
                elements.remove(index);
            }
            ArrayEdit::Move { from, to } if from < len && to < len => {
                if from == to {
                    return Ok(());
                }
                let element = elements.remove(from);
                elements.insert(to, element);
            }
            _ => return Err(invalid()),
        }
        Ok(())
    }

    pub(super) fn retain_bindings(
        &mut self,
        mut keep: impl FnMut(&str, PropertyCoord, &str) -> bool,
    ) {
        for (id, property) in &mut self.0 {
            let detached: Vec<_> = property
                .scalars()
                .filter_map(|(coord, scalar)| {
                    let variable = scalar.variable_id()?;
                    (!keep(id, coord, variable)).then_some(coord)
                })
                .collect();
            for coord in detached {
                Arc::make_mut(property)
                    .get_mut(coord)
                    .expect("binding coordinate came from this property")
                    .detach_binding();
            }
        }
    }

    pub(super) fn has_animation(&self) -> bool {
        self.0.values().any(|property| property.has_animation())
    }

    pub(super) fn visit_tracks(&mut self, mut update: impl FnMut(&mut ScalarTrack)) {
        for property in self.0.values_mut() {
            if !property.has_animation() {
                continue;
            }
            for scalar in Arc::make_mut(property).elements_mut().iter_mut().flatten() {
                if let Some(track) = scalar.track_mut() {
                    update(track);
                }
            }
        }
    }
}

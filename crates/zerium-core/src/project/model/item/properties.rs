//! Resolve property owners and apply changes to a detached item.
use std::ops::RangeInclusive;

use crate::{
    project::{
        ArrayEdit, EffectInstanceId, PropertyAddress, Scalar, ScalarAddress, SceneVariable,
        SceneVariableEditError, TimelineEditError, TimelineItem,
        animation::{AnimationTiming, ScalarTrack},
        model::{
            SceneDefinitions,
            properties::{Property, PropertyValues},
            scene::validate_binding,
        },
    },
    property::{PropertyError, PropertySchema, ScalarSchema, ScalarValue},
    time::FrameRate,
};

impl TimelineItem {
    pub(crate) fn property_values(
        &self,
        effect: Option<EffectInstanceId>,
    ) -> Option<&PropertyValues> {
        match effect {
            Some(id) => Some(&self.effect(id)?.properties),
            None => Some(&self.properties),
        }
    }

    fn property_values_mut(
        &mut self,
        address: &PropertyAddress,
    ) -> Result<&mut PropertyValues, PropertyError> {
        let missing = || PropertyError::MissingProperty {
            property_id: address.property_id().into(),
        };
        if self.id != address.item_id() {
            return Err(missing());
        }
        match address.effect_id() {
            Some(id) => Ok(&mut self.effect_mut(id).ok_or_else(missing)?.properties),
            None => Ok(&mut self.properties),
        }
    }

    pub(crate) fn scalar(&self, address: &ScalarAddress) -> Option<&Scalar> {
        if self.id != address.item_id() {
            return None;
        }
        self.property_values(address.effect_id())?
            .get(address.property().property_id(), address.coord())
    }

    fn scalar_mut(&mut self, address: &ScalarAddress) -> Option<&mut Scalar> {
        self.property_values_mut(address.property())
            .ok()?
            .get_mut(address.property().property_id(), address.coord())
    }

    pub fn has_animation(&self) -> bool {
        self.properties.has_animation()
            || self
                .effects
                .iter()
                .any(|effect| effect.properties.has_animation())
    }

    pub fn animated_properties(&self) -> Vec<ScalarAddress> {
        let mut addresses = Vec::new();
        for (address, property) in self.addressed_properties() {
            for (coord, scalar) in property.scalars() {
                if scalar.track().is_some() {
                    addresses.push(address.at(coord));
                }
            }
        }
        addresses
    }

    pub(crate) fn bindings(&self) -> Vec<(ScalarAddress, &str)> {
        let mut bindings = Vec::new();
        for (address, property) in self.addressed_properties() {
            for (coord, scalar) in property.scalars() {
                if let Some(id) = scalar.variable_id() {
                    bindings.push((address.at(coord), id));
                }
            }
        }
        bindings
    }

    fn addressed_properties(&self) -> Vec<(PropertyAddress, &Property)> {
        let mut properties = Vec::new();
        for (id, property) in self.properties.iter() {
            properties.push((PropertyAddress::new(self.id, None, id.clone()), property));
        }
        for effect in &self.effects {
            for (id, property) in effect.properties.iter() {
                properties.push((
                    PropertyAddress::new(self.id, Some(effect.id), id.clone()),
                    property,
                ));
            }
        }
        properties
    }

    pub(crate) fn set_property_value(
        &mut self,
        address: &ScalarAddress,
        schema: &PropertySchema,
        value: ScalarValue,
        rate: FrameRate,
    ) -> Result<(), TimelineEditError> {
        self.property_values_mut(address.property())?.set_constant(
            schema,
            address.coord(),
            value,
        )?;
        if address.effect_id().is_none()
            && self
                .schema()
                .and_then(|schema| schema.playback())
                .is_some_and(|playback| {
                    let id = address.property().property_id();
                    playback.playback_speed == id || playback.source_duration == id
                })
        {
            self.update_playback_duration(rate)?;
        }
        Ok(())
    }

    pub(crate) fn edit_array(
        &mut self,
        address: &PropertyAddress,
        schema: &PropertySchema,
        edit: ArrayEdit,
    ) -> Result<(), PropertyError> {
        self.property_values_mut(address)?.edit_array(schema, edit)
    }

    pub(crate) fn set_key_values(
        &mut self,
        address: &ScalarAddress,
        schema: &PropertySchema,
        targets: RangeInclusive<usize>,
        value: ScalarValue,
    ) -> Result<(), PropertyError> {
        let scalar = schema
            .scalar(address.coord())
            .ok_or_else(|| schema.invalid_value())?;
        self.animation_track_mut(address)
            .and_then(|track| track.set_values(scalar, targets, &value))
            .ok_or_else(|| schema.invalid_value())
    }

    pub(crate) fn animation_track_mut(
        &mut self,
        address: &ScalarAddress,
    ) -> Option<&mut ScalarTrack> {
        self.scalar_mut(address)?.track_mut()
    }

    pub(crate) fn enable_animation(
        &mut self,
        address: &ScalarAddress,
        contract: &ScalarSchema,
    ) -> Option<()> {
        let duration = self.duration();
        let scalar = self.scalar_mut(address)?;
        let Scalar::Constant(value) = scalar else {
            return None;
        };
        *scalar = Scalar::Animated(ScalarTrack::from_value(value.clone(), contract, duration)?);
        Some(())
    }

    pub(crate) fn set_animation_timing(
        &mut self,
        address: &ScalarAddress,
        contract: &ScalarSchema,
        timing: &AnimationTiming,
        value: ScalarValue,
    ) -> Option<()> {
        let duration = self.duration();
        let scalar = self.scalar_mut(address)?;
        if scalar.variable_id().is_some() {
            return None;
        }
        *scalar = Scalar::Animated(ScalarTrack::from_timing(timing, value, contract, duration)?);
        Some(())
    }

    pub(crate) fn disable_animation(
        &mut self,
        address: &ScalarAddress,
        value: ScalarValue,
    ) -> Option<()> {
        let scalar = self.scalar_mut(address)?;
        scalar.track()?;
        *scalar = Scalar::Constant(value);
        Some(())
    }

    pub(crate) fn bind_variable(
        &mut self,
        scenes: &SceneDefinitions,
        target: &ScalarAddress,
        variable: &SceneVariable,
    ) -> Result<(), SceneVariableEditError> {
        validate_binding(scenes, self, target, &variable.ty())?;
        self.scalar_mut(target)
            .ok_or(SceneVariableEditError::TargetNotFound)?
            .bind(variable.id())
    }

    pub(crate) fn unbind_variable(
        &mut self,
        target: &ScalarAddress,
        variable_id: &str,
        value: ScalarValue,
    ) -> Result<(), SceneVariableEditError> {
        let scalar = self
            .scalar_mut(target)
            .filter(|scalar| scalar.variable_id() == Some(variable_id))
            .ok_or(SceneVariableEditError::TargetNotFound)?;
        *scalar = Scalar::Constant(value);
        Ok(())
    }

    pub(crate) fn add_scene_argument(&mut self, schema: &PropertySchema) {
        self.properties.insert_defaults(schema);
    }

    pub(crate) fn remove_scene_argument(&mut self, id: &str) {
        self.properties.remove(id);
    }
}

//! Shared semantic validation for declarative schemas.

use std::collections::HashSet;

use crate::{
    localized_text::LocalizedText,
    plugin::PluginError,
    property::{PropertySchema, ScalarPropertyType},
};

/// Validates an identifier used only for manifest lookup and namespacing.
pub(crate) fn validate_logical_id(kind: &str, id: &str) -> Result<(), PluginError> {
    let mut bytes = id.bytes();
    let valid = bytes
        .next()
        .is_some_and(|byte| byte.is_ascii_alphanumeric())
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte));
    valid.then_some(()).ok_or_else(|| {
        PluginError::InvalidDefinition(format!(
            "{kind} ID '{id}' must start with an ASCII letter or digit and contain only ASCII letters, digits, '.', '_', or '-'"
        ))
    })
}

/// Validates an identifier emitted directly into a shader module.
pub fn validate_wgsl_identifier(kind: &str, id: &str) -> Result<(), PluginError> {
    let mut bytes = id.bytes();
    let valid_syntax = bytes
        .next()
        .is_some_and(|byte| byte == b'_' || byte.is_ascii_alphabetic())
        && bytes.all(|byte| byte == b'_' || byte.is_ascii_alphanumeric());
    if !valid_syntax {
        return Err(PluginError::InvalidDefinition(format!(
            "{kind} ID '{id}' must be an ASCII WGSL identifier"
        )));
    }
    if id == "_" || id.starts_with("__") || naga::keywords::wgsl::RESERVED.contains(&id) {
        return Err(PluginError::InvalidDefinition(format!(
            "{kind} ID '{id}' is reserved by WGSL"
        )));
    }
    Ok(())
}

pub(crate) fn validate_catalog_entry(
    kind: &str,
    id: &str,
    label: &LocalizedText,
    icon: &str,
    tags: &[String],
) -> Result<(), PluginError> {
    validate_logical_id(kind, id)?;
    if label.is_empty() {
        return Err(PluginError::InvalidDefinition(format!(
            "{kind} '{id}' label must not be empty"
        )));
    }
    if !icon
        .as_bytes()
        .first()
        .is_some_and(u8::is_ascii_alphanumeric)
        || !icon
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_".contains(&byte))
    {
        return Err(PluginError::InvalidDefinition(format!(
            "{kind} '{id}' icon must be an icon ID containing ASCII letters, digits, '-' or '_' and starting with a letter or digit"
        )));
    }
    validate_search_tags(kind, id, tags)
}

pub(crate) fn validate_unique_ids<'a>(
    kind: &str,
    ids: impl IntoIterator<Item = &'a str>,
) -> Result<(), PluginError> {
    let mut unique = HashSet::new();
    for id in ids {
        if !unique.insert(id) {
            return Err(PluginError::InvalidDefinition(format!(
                "duplicate {kind} ID '{id}'"
            )));
        }
    }
    Ok(())
}

pub(crate) fn validate_search_tags(
    kind: &str,
    id: &str,
    tags: &[String],
) -> Result<(), PluginError> {
    let mut normalized = HashSet::new();
    for tag in tags {
        let trimmed = tag.trim();
        if trimmed.is_empty() || trimmed != tag {
            return Err(PluginError::InvalidDefinition(format!(
                "{kind} '{id}' search tags must be non-empty and have no surrounding whitespace"
            )));
        }
        if !normalized.insert(trimmed.to_lowercase()) {
            return Err(PluginError::InvalidDefinition(format!(
                "{kind} '{id}' has duplicate search tag '{tag}'"
            )));
        }
    }
    Ok(())
}

/// Property references checked in the context of one capability or editor.
pub(crate) struct PropertyReferences<'a> {
    context: &'a str,
    properties: &'a [PropertySchema],
}

impl<'a> PropertyReferences<'a> {
    pub(crate) fn new(context: &'a str, properties: &'a [PropertySchema]) -> Self {
        Self {
            context,
            properties,
        }
    }

    pub(crate) fn check(
        &self,
        property_id: &str,
        expected: &str,
        valid: impl FnOnce(&PropertySchema) -> bool,
    ) -> Result<&'a PropertySchema, PluginError> {
        let property = self
            .properties
            .iter()
            .find(|property| property.id() == property_id)
            .ok_or_else(|| {
                PluginError::InvalidDefinition(format!(
                    "{} references missing property '{property_id}'",
                    self.context
                ))
            })?;
        if !valid(property) {
            return Err(PluginError::InvalidDefinition(format!(
                "{} property '{property_id}' must be {expected}",
                self.context
            )));
        }
        Ok(property)
    }

    pub(crate) fn scalar(
        &self,
        id: &str,
        ty: ScalarPropertyType,
    ) -> Result<&'a PropertySchema, PluginError> {
        self.check(id, &format!("a {ty:?} value"), |property| {
            property
                .single_scalar()
                .is_some_and(|scalar| scalar.ty() == ty)
        })
    }

    pub(crate) fn pair(&self, id: &str) -> Result<&'a PropertySchema, PluginError> {
        self.check(id, "a tuple of two f32 values", |property| {
            property.array_bounds().is_none() && is_f32_pair(property)
        })
    }

    /// Two placement axes, each selecting start (0), center (1), or end (2).
    pub(crate) fn origin(&self, id: &str) -> Result<&'a PropertySchema, PluginError> {
        self.check(
            id,
            "a tuple of two enums each containing exactly 0..=2",
            |property| {
                let components = property.components();
                property.array_bounds().is_none()
                    && components.len() == 2
                    && components
                        .iter()
                        .all(|component| component.has_enum_values(&[0, 1, 2]))
            },
        )
    }
}

pub(crate) fn is_f32_pair(schema: &PropertySchema) -> bool {
    let components = schema.components();
    components.len() == 2
        && components
            .iter()
            .all(|component| component.ty() == ScalarPropertyType::F32)
}

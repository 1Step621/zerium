use std::{mem::size_of, sync::Arc};

use crate::{
    plugin::{PluginError, schema::validation::validate_wgsl_identifier},
    project::SampledProperties,
    property::{PropertySchema, ScalarPropertyType, ScalarValue},
};

/// Property blocks are copied for every rendered instance/pass. Large data belongs in a separate
/// resource, not in this per-frame ABI.
pub(crate) const MAX_PROPERTY_BLOCK_BYTES: usize = 8 * 1024 * 1024;

/// Declarations and their compiled shader offsets share one immutable contract.
#[derive(Clone, Debug, PartialEq)]
pub struct PropertyLayout {
    properties: Arc<[PropertySchema]>,
    fields: Arc<[PropertyLayoutField]>,
    header_size: usize,
    worst_case_size: usize,
}

/// The subset of property types visible to the shader.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShaderScalar {
    F32,
    I32,
    U32,
    Bool,
    Color,
}

impl ShaderScalar {
    fn from_type(ty: ScalarPropertyType) -> Option<Self> {
        Some(match ty {
            ScalarPropertyType::F64
            | ScalarPropertyType::File
            | ScalarPropertyType::String
            | ScalarPropertyType::Path => {
                return None;
            }
            ScalarPropertyType::F32 => Self::F32,
            ScalarPropertyType::I32 => Self::I32,
            ScalarPropertyType::U32 | ScalarPropertyType::Enum(_) => Self::U32,
            ScalarPropertyType::Bool => Self::Bool,
            ScalarPropertyType::Color => Self::Color,
        })
    }

    fn size(self) -> usize {
        match self {
            Self::Color => 4 * size_of::<u32>(),
            _ => size_of::<u32>(),
        }
    }
}

/// Byte offsets and component indices are shared by the packer and shader generator.
#[derive(Clone, Debug, PartialEq)]
pub struct PropertyLayoutField {
    property_index: usize,
    offset: usize,
    stride: usize,
    components: Box<[ShaderComponent]>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShaderComponent {
    pub index: usize,
    pub offset: usize,
    pub ty: ShaderScalar,
}

impl PropertyLayoutField {
    fn compile(property_index: usize, offset: usize, schema: &PropertySchema) -> Self {
        let mut stride = 0;
        let components = schema
            .components()
            .iter()
            .enumerate()
            .filter_map(|(index, scalar)| {
                let ty = ShaderScalar::from_type(scalar.ty())?;
                let offset = stride;
                stride += ty.size();
                Some(ShaderComponent { index, offset, ty })
            })
            .collect();
        Self {
            property_index,
            offset,
            stride,
            components,
        }
    }

    pub fn offset(&self) -> usize {
        self.offset
    }
    pub fn stride(&self) -> usize {
        self.stride
    }
    pub fn components(&self) -> &[ShaderComponent] {
        &self.components
    }
}

impl PropertyLayout {
    pub(crate) fn compile(
        owner_kind: &str,
        owner_id: &str,
        properties: Vec<PropertySchema>,
    ) -> Result<Self, PluginError> {
        let mut ids = std::collections::HashSet::new();
        let mut shader_fields = std::collections::HashSet::from(["_raw".to_owned()]);
        let mut fields = Vec::with_capacity(properties.len());
        let mut header_size = 0_usize;
        let mut worst_case_size = 0_usize;
        for (property_index, property) in properties.iter().enumerate() {
            let id = property.id();
            validate_wgsl_identifier("property", id)?;
            if !ids.insert(id) {
                return Err(PluginError::InvalidDefinition(format!(
                    "{owner_kind} '{owner_id}' has duplicate property ID '{id}'"
                )));
            }
            let layout = PropertyLayoutField::compile(property_index, header_size, property);
            let value_size = layout.stride;
            if value_size == 0 {
                continue;
            }
            let array = property.array_bounds();
            let field = if array.is_some() {
                format!("{id}_len")
            } else {
                id.to_owned()
            };
            if !shader_fields.insert(field.clone()) {
                return Err(PluginError::InvalidDefinition(format!(
                    "{owner_kind} '{owner_id}' has conflicting shader property field '{field}'"
                )));
            }
            let size = if array.is_some() { 8 } else { value_size };
            let next = header_size.checked_add(size).ok_or_else(|| {
                PluginError::InvalidDefinition(format!(
                    "{owner_kind} '{owner_id}' property layout overflow"
                ))
            })?;
            fields.push(layout);
            header_size = next;
            let payload_size = if let Some(array) = array {
                value_size.checked_mul(*array.end()).ok_or_else(|| {
                    PluginError::InvalidDefinition("property ABI maximum size overflows".into())
                })?
            } else {
                0
            };
            worst_case_size = worst_case_size
                .checked_add(size)
                .and_then(|total| total.checked_add(payload_size))
                .ok_or_else(|| property_budget_error(owner_kind, owner_id))?;
        }

        if worst_case_size > MAX_PROPERTY_BLOCK_BYTES {
            return Err(property_budget_error(owner_kind, owner_id));
        }

        Ok(Self {
            properties: properties.into(),
            fields: fields.into(),
            header_size,
            worst_case_size,
        })
    }

    pub fn properties(&self) -> &[PropertySchema] {
        &self.properties
    }

    pub fn fields(&self) -> Vec<(&PropertySchema, &PropertyLayoutField)> {
        self.fields
            .iter()
            .map(|field| (&self.properties[field.property_index], field))
            .collect()
    }

    /// Pack properties sampled with this layout.
    pub(crate) fn pack(&self, values: &SampledProperties) -> Option<Vec<u8>> {
        let mut size = self.header_size;
        for field in self.fields.iter() {
            let property = &self.properties[field.property_index];
            if property.array_bounds().is_some() {
                let len = values.array_len(property.id())?;
                size = size.checked_add(len.checked_mul(field.stride)?)?;
            }
        }
        if size > self.worst_case_size {
            return None;
        }

        let mut bytes = Vec::with_capacity(size);
        bytes.resize(self.header_size, 0);
        for field in self.fields.iter() {
            let property = &self.properties[field.property_index];
            let elements = values.elements(property.id())?;
            let mut payload = field.offset;
            if property.array_bounds().is_some() {
                payload = bytes.len();
                write_u32(&mut bytes, field.offset, payload as u32);
                write_u32(&mut bytes, field.offset + 4, elements.len() as u32);
                bytes.resize(payload + elements.len() * field.stride, 0);
            }
            for element in elements {
                for component in field.components() {
                    pack_scalar(
                        &mut bytes,
                        payload + component.offset,
                        component.ty,
                        element.get(component.index)?,
                    )?;
                }
                payload += field.stride;
            }
        }
        debug_assert_eq!(bytes.len(), size);
        Some(bytes)
    }
}

fn property_budget_error(owner_kind: &str, owner_id: &str) -> PluginError {
    PluginError::InvalidDefinition(format!(
        "{owner_kind} '{owner_id}' property ABI exceeds the {} byte budget",
        MAX_PROPERTY_BLOCK_BYTES
    ))
}

fn pack_scalar(
    bytes: &mut [u8],
    offset: usize,
    ty: ShaderScalar,
    value: &ScalarValue,
) -> Option<()> {
    match (ty, value) {
        (ShaderScalar::F32, ScalarValue::F32(value)) => {
            write_u32(bytes, offset, value.to_bits());
        }
        (ShaderScalar::I32, ScalarValue::I32(value)) => {
            write_u32(bytes, offset, *value as u32);
        }
        (ShaderScalar::U32, ScalarValue::U32(value))
        | (ShaderScalar::U32, ScalarValue::Enum(value)) => {
            write_u32(bytes, offset, *value);
        }
        (ShaderScalar::Bool, ScalarValue::Bool(value)) => {
            write_u32(bytes, offset, u32::from(*value));
        }
        (ShaderScalar::Color, ScalarValue::Color(values)) => {
            for (index, value) in values.iter().enumerate() {
                write_u32(bytes, offset + index * 4, value.to_bits());
            }
        }
        _ => return None,
    }
    Some(())
}

fn write_u32(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

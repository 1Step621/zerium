use zerium_core::{
    plugin::{PropertyLayout, PropertyLayoutField, ShaderScalar},
    property::PropertySchema,
};

use crate::generate::contract::PropertyScope;

struct Field<'a> {
    schema: &'a PropertySchema,
    layout: &'a PropertyLayoutField,
    tuple_name: Option<String>,
}

impl Field<'_> {
    fn type_name(&self) -> String {
        self.tuple_name
            .clone()
            .unwrap_or_else(|| scalar_type_name(self.layout.components()[0].ty).to_owned())
    }

    fn expression(&self, mut emit: impl FnMut(ShaderScalar, usize) -> String) -> String {
        let mut values = self
            .layout
            .components()
            .iter()
            .map(|component| emit(component.ty, component.offset));
        match &self.tuple_name {
            Some(name) => format!("{name}({})", values.collect::<Vec<_>>().join(", ")),
            None => values.next().expect("shader field has a component"),
        }
    }

    fn load(&self, raw: &str, offset: &str) -> String {
        self.expression(|ty, relative| {
            if relative == 0 {
                scalar_load(ty, raw, offset)
            } else {
                scalar_load(ty, raw, &format!("{offset} + {relative}u"))
            }
        })
    }

    fn zero(&self) -> String {
        self.expression(|ty, _| scalar_zero(ty).to_owned())
    }
}

pub(crate) fn interface(layout: &PropertyLayout, scope: PropertyScope) -> String {
    let fields = layout
        .fields()
        .into_iter()
        .enumerate()
        .map(|(index, (schema, layout))| Field {
            schema,
            layout,
            tuple_name: schema
                .is_tuple()
                .then(|| format!("ZeriumPropsTuple{index}")),
        })
        .collect::<Vec<_>>();
    if fields.is_empty() {
        return String::new();
    }

    let stores_raw = fields
        .iter()
        .any(|field| field.schema.array_bounds().is_some());
    let (raw_module, raw_load_function, arguments, raw_arguments) = match scope {
        PropertyScope::Item => (
            "item",
            "item_props",
            "instance_index: u32",
            "instance_index",
        ),
        PropertyScope::Pass => ("effect_state", "pass_props", "", ""),
    };
    let mut source = format!(
        r#"import package::generated::_internal::properties::{{
    ZeriumRawProps,
    read_bool,
    read_f32,
    read_i32,
    read_u32
}};
import package::generated::_internal::{raw_module}::{raw_load_function};

"#
    );
    append_tuple_structs(&mut source, &fields);
    append_props_struct(&mut source, &fields, stores_raw);
    append_props_function(
        &mut source,
        &fields,
        stores_raw,
        raw_load_function,
        arguments,
        raw_arguments,
    );
    append_array_accessors(&mut source, &fields);
    source
}

fn append_tuple_structs(source: &mut String, fields: &[Field<'_>]) {
    for field in fields {
        let Some(tuple_name) = &field.tuple_name else {
            continue;
        };
        source.push_str(&format!("struct {tuple_name} {{\n"));
        for component in field.layout.components() {
            source.push_str(&format!(
                "    v{}: {},\n",
                component.index,
                scalar_type_name(component.ty)
            ));
        }
        source.push_str("}\n\n");
    }
}

fn append_props_struct(source: &mut String, fields: &[Field<'_>], stores_raw: bool) {
    source.push_str("struct ZeriumProps {\n");
    if stores_raw {
        source.push_str("    _raw: ZeriumRawProps,\n");
    }
    for field in fields {
        if field.schema.array_bounds().is_some() {
            source.push_str(&format!("    {}_len: u32,\n", field.schema.id()));
        } else {
            source.push_str(&format!(
                "    {}: {},\n",
                field.schema.id(),
                field.type_name()
            ));
        }
    }
    source.push_str("}\n\n");
}

fn append_props_function(
    source: &mut String,
    fields: &[Field<'_>],
    stores_raw: bool,
    raw_load_function: &str,
    arguments: &str,
    raw_arguments: &str,
) {
    source.push_str(&format!("fn props({arguments}) -> ZeriumProps {{\n"));
    source.push_str(&format!(
        "    let raw = {raw_load_function}({raw_arguments});\n"
    ));
    let mut loads = Vec::new();
    if stores_raw {
        loads.push("raw".to_owned());
    }
    for field in fields {
        let load = if field.schema.array_bounds().is_some() {
            format!("read_u32(raw, {}u)", field.layout.offset() + 4)
        } else {
            field.load("raw", &format!("{}u", field.layout.offset()))
        };
        loads.push(load);
    }

    source.push_str(&format!(
        "    return ZeriumProps(\n        {},\n    );\n}}\n",
        loads.join(",\n        ")
    ));
}

fn append_array_accessors(source: &mut String, fields: &[Field<'_>]) {
    for field in fields {
        if field.schema.array_bounds().is_none() {
            continue;
        }
        source.push_str(&format!(
            "\nfn get_{id}(properties: ZeriumProps, index: u32) -> {ty} {{\n",
            id = field.schema.id(),
            ty = field.type_name(),
        ));
        source.push_str(&format!(
            "    if index >= properties.{id}_len {{\n        return {zero};\n    }}\n",
            id = field.schema.id(),
            zero = field.zero(),
        ));
        source.push_str(&format!(
            "    let byte_offset = read_u32(properties._raw, {}u) + index * {}u;\n",
            field.layout.offset(),
            field.layout.stride(),
        ));
        source.push_str(&format!(
            "    return {};\n}}\n",
            field.load("properties._raw", "byte_offset")
        ));
    }
}

fn scalar_type_name(ty: ShaderScalar) -> &'static str {
    match ty {
        ShaderScalar::F32 => "f32",
        ShaderScalar::I32 => "i32",
        ShaderScalar::U32 => "u32",
        ShaderScalar::Bool => "bool",
        ShaderScalar::Color => "vec4<f32>",
    }
}

fn scalar_zero(ty: ShaderScalar) -> &'static str {
    match ty {
        ShaderScalar::F32 => "0.0",
        ShaderScalar::I32 => "0i",
        ShaderScalar::U32 => "0u",
        ShaderScalar::Bool => "false",
        ShaderScalar::Color => "vec4(0.0)",
    }
}

fn scalar_load(ty: ShaderScalar, raw: &str, offset: &str) -> String {
    match ty {
        ShaderScalar::F32 => format!("read_f32({raw}, {offset})"),
        ShaderScalar::I32 => format!("read_i32({raw}, {offset})"),
        ShaderScalar::U32 => {
            format!("read_u32({raw}, {offset})")
        }
        ShaderScalar::Bool => format!("read_bool({raw}, {offset})"),
        ShaderScalar::Color => format!(
            "vec4(read_f32({raw}, {offset}), read_f32({raw}, {offset} + 4u), \
             read_f32({raw}, {offset} + 8u), read_f32({raw}, {offset} + 12u))"
        ),
    }
}

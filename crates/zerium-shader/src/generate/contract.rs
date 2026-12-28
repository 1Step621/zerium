use std::collections::BTreeMap;

use wesl::syntax::ModulePath;
use zerium_core::plugin::{PluginEntries, PluginError, PropertyLayout, validate_wgsl_identifier};

#[derive(Clone, Copy)]
pub(crate) enum PropertyScope {
    Item,
    Pass,
}

pub(crate) struct ShaderContract<'a> {
    pub(crate) scope: PropertyScope,
    pub(crate) layout: &'a PropertyLayout,
    pub(crate) input_ids: Vec<String>,
}

pub(crate) fn shader_contracts(
    entries: &PluginEntries,
) -> Result<BTreeMap<String, ShaderContract<'_>>, PluginError> {
    let mut contracts = BTreeMap::new();
    for schema in entries.items() {
        if let Some(render) = schema.render() {
            insert_contract(
                &mut contracts,
                schema.id(),
                ShaderContract {
                    scope: PropertyScope::Item,
                    layout: render.property_layout(),
                    input_ids: schema
                        .inputs()
                        .iter()
                        .map(|input| input.id().to_owned())
                        .collect(),
                },
            )?;
        }
    }

    for schema in entries.effects() {
        if !schema
            .render()
            .passes()
            .iter()
            .any(|pass| pass.shader_module().is_some())
        {
            continue;
        }
        insert_contract(
            &mut contracts,
            schema.id(),
            ShaderContract {
                scope: PropertyScope::Pass,
                layout: schema.property_layout(),
                input_ids: schema
                    .inputs()
                    .iter()
                    .map(|input| input.id().to_owned())
                    .collect(),
            },
        )?;
    }

    Ok(contracts)
}

pub(crate) fn property_module(entity: &str) -> ModulePath {
    let mut module = ModulePath::new_root();
    module.push("generated");
    module.push(entity);
    module
}

pub(crate) fn image_module(entity: &str, input: &str) -> ModulePath {
    let mut module = property_module(entity);
    module.push("inputs");
    module.push(input);
    module
}

fn insert_contract<'a>(
    contracts: &mut BTreeMap<String, ShaderContract<'a>>,
    module: &str,
    contract: ShaderContract<'a>,
) -> Result<(), PluginError> {
    validate_wgsl_identifier("generated entity module", module)?;

    if contracts.contains_key(module) {
        return Err(PluginError::InvalidDefinition(format!(
            "item and effect share generated entity ID '{module}'; use distinct IDs"
        )));
    }

    contracts.insert(module.to_owned(), contract);
    Ok(())
}

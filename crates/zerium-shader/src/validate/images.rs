//! Determine image dependencies for a single pipeline, including helper calls.
use std::collections::BTreeMap;

use naga::{
    Function, Module,
    valid::{FunctionInfo, ModuleInfo},
};
use zerium_core::plugin::TextureInput;

use super::{ImageAccess, ImageRead};
use crate::{ImageBinding, SEQUENCE_METADATA_BINDING, SEQUENCE_TEXTURE_BINDING};

pub(super) fn reflect(
    module: &Module,
    info: &ModuleInfo,
    entries: &[&str],
    inputs: &[TextureInput],
) -> Vec<ImageRead> {
    let mut reads = BTreeMap::new();
    let mut pending = Vec::new();
    let mut visited = vec![false; module.functions.len()];
    let mut visit = |function: &Function, usage: &FunctionInfo, pending: &mut Vec<_>| {
        for (_, expr) in function.expressions.iter() {
            let naga::Expression::GlobalVariable(id) = *expr else {
                continue;
            };
            let Some(slot) = &module.global_variables[id].binding else {
                continue;
            };
            if slot.group != 1 || usage[id].is_empty() {
                continue;
            }
            let Some(binding) = ImageBinding::all()
                .into_iter()
                .find(|b| slot.binding == b.texture() || slot.binding == b.metadata())
            else {
                continue;
            };
            let access = if slot.binding == binding.texture() {
                ImageAccess::Pixels
            } else if inputs
                .get(binding.index())
                .is_some_and(TextureInput::is_sequence)
            {
                sequence_access(module, usage)
            } else {
                ImageAccess::Metadata
            };
            let read = reads
                .entry(binding.index())
                .or_insert(ImageRead { binding, access });
            read.access = read.access.max(access);
        }
        callees(&function.body, pending);
    };
    for (index, entry) in module.entry_points.iter().enumerate() {
        if entries.contains(&entry.name.as_str()) {
            visit(&entry.function, info.get_entry_point(index), &mut pending);
        }
    }
    while let Some(id) = pending.pop() {
        if !std::mem::replace(&mut visited[id.index()], true) {
            visit(&module.functions[id], &info[id], &mut pending);
        }
    }
    reads.into_values().collect()
}

// Each generated helper refers directly to its own range uniform. Check shared
// resources within that helper's call tree so a sibling sequence can independently
// use count(), info() or sample() in the same entry point.
fn sequence_access(module: &Module, usage: &FunctionInfo) -> ImageAccess {
    let uses = |binding| {
        module.global_variables.iter().any(|(id, global)| {
            global
                .binding
                .as_ref()
                .is_some_and(|slot| slot.group == 1 && slot.binding == binding)
                && !usage[id].is_empty()
        })
    };
    if uses(SEQUENCE_TEXTURE_BINDING) {
        ImageAccess::Pixels
    } else if uses(SEQUENCE_METADATA_BINDING) {
        ImageAccess::Metadata
    } else {
        ImageAccess::Count
    }
}

/// Walk actual calls, including void functions and calls nested in control flow.
fn callees(block: &naga::Block, pending: &mut Vec<naga::Handle<naga::Function>>) {
    use naga::Statement;
    for statement in block {
        match statement {
            Statement::Call { function, .. } => pending.push(*function),
            Statement::Block(body) => callees(body, pending),
            Statement::If { accept, reject, .. } => {
                callees(accept, pending);
                callees(reject, pending);
            }
            Statement::Switch { cases, .. } => {
                for case in cases {
                    callees(&case.body, pending);
                }
            }
            Statement::Loop {
                body, continuing, ..
            } => {
                callees(body, pending);
                callees(continuing, pending);
            }
            _ => {}
        }
    }
}

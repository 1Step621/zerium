//! Calculation declarations and validation of scene-variable dependencies.
use std::collections::{HashMap, HashSet, VecDeque};

use serde::{Deserialize, Serialize};

use crate::{
    plugin::script::Script,
    project::{SceneValidationError, model::scene::SceneDefinition},
    property::ScalarPropertyType,
};

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SceneCalculationInput {
    pub name: String,
    pub variable_id: String,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SceneCalculation {
    pub inputs: Vec<SceneCalculationInput>,
    pub script: Script,
}

/// An input name is whatever the script engine accepts as a binding identifier,
/// so validating it by compiling a throwaway script keeps one source of truth.
pub(crate) fn valid_input_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
        && Script::new(format!("let {name} = 0; {name}"))
            .validate()
            .is_ok()
}

pub(crate) struct VariablePlan {
    pub(crate) order: Vec<usize>,
    pub(crate) indices: HashMap<String, usize>,
}

impl SceneDefinition {
    /// UI order does not affect dependency order. This validation is shared by
    /// editing and loading; script errors remain saveable while being authored.
    pub fn validate_calculations(&self) -> Result<(), SceneValidationError> {
        self.variable_plan()
            .as_ref()
            .map(|_| ())
            .map_err(Clone::clone)
    }

    pub(crate) fn variable_plan(&self) -> &Result<VariablePlan, SceneValidationError> {
        self.variables
            .plan
            .get_or_init(|| self.compile_variable_plan())
    }

    fn compile_variable_plan(&self) -> Result<VariablePlan, SceneValidationError> {
        let mut ids = HashSet::new();
        for variable in self.variables().iter() {
            if let Some(argument) = variable.as_argument() {
                argument.validate()?;
            }
            if variable.id().trim().is_empty() || variable.label().trim().is_empty() {
                return Err(SceneValidationError::InvalidVariableIdentity {
                    variable_id: variable.id().to_owned(),
                });
            }
            if !ids.insert(variable.id()) {
                return Err(SceneValidationError::DuplicateVariableId {
                    variable_id: variable.id().to_owned(),
                });
            }
            if let Some(calculation) = variable.calculation() {
                let (ScalarPropertyType::F32
                | ScalarPropertyType::I32
                | ScalarPropertyType::U32
                | ScalarPropertyType::Bool
                | ScalarPropertyType::Color
                | ScalarPropertyType::String) = variable.ty()
                else {
                    return Err(SceneValidationError::UnsupportedCalculationType {
                        variable_id: variable.id().to_owned(),
                    });
                };
                let mut aliases = HashSet::new();
                for input in &calculation.inputs {
                    if !valid_input_name(&input.name) || !aliases.insert(&input.name) {
                        return Err(SceneValidationError::InvalidInputName {
                            variable_id: variable.id().to_owned(),
                            name: input.name.clone(),
                        });
                    }
                    if self.variable(&input.variable_id).is_none() {
                        return Err(SceneValidationError::MissingInputVariable {
                            variable_id: variable.id().to_owned(),
                            name: input.name.clone(),
                            target: input.variable_id.clone(),
                        });
                    }
                }
            }
        }
        let indices = self
            .variables()
            .iter()
            .enumerate()
            .map(|(index, variable)| (variable.id().to_owned(), index))
            .collect::<HashMap<_, _>>();
        let order = self.calculation_order(&indices);
        if order.len() != self.variables().len() {
            return Err(SceneValidationError::CalculationCycle);
        }
        Ok(VariablePlan { order, indices })
    }

    fn calculation_order(&self, indices: &HashMap<String, usize>) -> Vec<usize> {
        let mut remaining = vec![0; self.variables().len()];
        let mut dependants = vec![Vec::new(); self.variables().len()];
        for (index, variable) in self.variables().iter().enumerate() {
            if let Some(calculation) = variable.calculation() {
                for input in &calculation.inputs {
                    let dependency = indices[&input.variable_id];
                    remaining[index] += 1;
                    dependants[dependency].push(index);
                }
            }
        }
        let mut ready = remaining
            .iter()
            .enumerate()
            .filter_map(|(i, &n)| (n == 0).then_some(i))
            .collect::<VecDeque<_>>();
        let mut order = Vec::with_capacity(self.variables().len());
        while let Some(index) = ready.pop_front() {
            order.push(index);
            for &dependent in &dependants[index] {
                remaining[dependent] -= 1;
                if remaining[dependent] == 0 {
                    ready.push_back(dependent);
                }
            }
        }
        order
    }
}

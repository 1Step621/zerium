//! Demand-driven variable evaluation and caches owned by evaluation consumers.
use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex, OnceLock},
};

use rhai::Scope;

use crate::{
    plugin::{
        ScriptError,
        script::{from_dynamic, to_dynamic},
    },
    project::{
        CalculationFailure, SceneCalculation, SceneDefinition, SceneId,
        model::scene::{SceneArgument, SceneVariable, VariableRevision},
    },
    property::{ScalarPropertyType, ScalarValue},
};

/// Shared by the live editor and snapshots. Results belong to one revision of
/// the variables they were computed from.
#[derive(Default)]
pub(crate) struct SceneEvaluationCache {
    revisions: Mutex<HashMap<SceneId, CachedVariables>>,
}

struct CachedVariables {
    revision: VariableRevision,
    runtime: Arc<VariableRuntime>,
}

#[derive(Default)]
struct VariableRuntime {
    defaults: OnceLock<Arc<SceneEvaluation>>,
    calculations: Mutex<HashMap<String, VecDeque<CalculationResult>>>,
}

impl SceneEvaluationCache {
    fn runtime(&self, scene: &SceneDefinition) -> Arc<VariableRuntime> {
        let revision = scene.variable_revision();
        let mut revisions = self
            .revisions
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if let Some(cached) = revisions.get(&scene.id())
            && cached.revision == revision
        {
            return cached.runtime.clone();
        }
        let runtime = Arc::default();
        revisions.retain(|_, cached| cached.revision.is_live());
        revisions.insert(
            scene.id(),
            CachedVariables {
                revision,
                runtime: Arc::clone(&runtime),
            },
        );
        runtime
    }

    pub(crate) fn evaluator<'a>(&self, scene: &'a SceneDefinition) -> VariableEvaluator<'a> {
        VariableEvaluator::new(self, scene, |argument| {
            Ok(argument.scalar().default_value())
        })
    }

    pub(crate) fn default_variables(&self, scene: &SceneDefinition) -> Arc<SceneEvaluation> {
        self.runtime(scene)
            .defaults
            .get_or_init(|| {
                let evaluation = self.evaluator(scene);
                let order = match scene.variable_plan() {
                    Ok(plan) => plan.order.clone(),
                    Err(_) => (0..scene.variables().len()).collect(),
                };
                Arc::new(SceneEvaluation {
                    values: order
                        .into_iter()
                        .map(|index| {
                            let id = scene.variables()[index].id();
                            (id.to_owned(), evaluation.get(id))
                        })
                        .collect(),
                })
            })
            .clone()
    }
}

impl SceneCalculation {
    fn evaluate(
        &self,
        inputs: &[ScalarValue],
        output_type: &ScalarPropertyType,
    ) -> Result<ScalarValue, ScriptError> {
        let mut scope = Scope::new();
        for (input, value) in self.inputs.iter().zip(inputs) {
            scope.push_constant_dynamic(input.name.clone(), to_dynamic(value));
        }
        self.script
            .evaluate(&mut scope)
            .and_then(|value| from_dynamic(value, output_type))
    }
}

/// Results are local to one scene instance and one sample. Failed calculations
/// have no value; their dependants fail too, while unrelated outputs still work.
#[derive(Default, Debug)]
pub struct SceneEvaluation {
    values: HashMap<String, Result<ScalarValue, CalculationFailure>>,
}

impl SceneEvaluation {
    pub fn get(&self, id: &str) -> Option<&Result<ScalarValue, CalculationFailure>> {
        self.values.get(id)
    }
}

struct CalculationResult {
    inputs: Vec<ScalarValue>,
    result: Result<ScalarValue, ScriptError>,
}

/// One demand-driven evaluation scope. Cross-scene arguments are resolved only
/// when a connected output reads them; local results are shared by its consumers.
type ArgumentResolver<'a> = dyn Fn(&SceneArgument) -> Result<ScalarValue, CalculationFailure> + 'a;

pub(crate) struct VariableEvaluator<'a> {
    scene: &'a SceneDefinition,
    runtime: Arc<VariableRuntime>,
    argument: Box<ArgumentResolver<'a>>,
    values: RefCell<HashMap<String, Result<ScalarValue, CalculationFailure>>>,
}

impl<'a> VariableEvaluator<'a> {
    pub(crate) fn new(
        cache: &SceneEvaluationCache,
        scene: &'a SceneDefinition,
        argument: impl Fn(&SceneArgument) -> Result<ScalarValue, CalculationFailure> + 'a,
    ) -> Self {
        Self {
            scene,
            runtime: cache.runtime(scene),
            argument: Box::new(argument),
            values: RefCell::default(),
        }
    }

    pub(crate) fn get(&self, id: &str) -> Result<ScalarValue, CalculationFailure> {
        if let Some(value) = self.values.borrow().get(id).cloned() {
            return value;
        }
        let plan = self
            .scene
            .variable_plan()
            .as_ref()
            .map_err(|error| CalculationFailure::InvalidGraph(error.clone()))?;
        let index = plan
            .indices
            .get(id)
            .ok_or_else(|| CalculationFailure::MissingVariable(id.to_owned()))?;
        let mut pending = vec![(*index, false)];
        while let Some((index, ready)) = pending.pop() {
            let variable = &self.scene.variables()[index];
            if self.values.borrow().contains_key(variable.id()) {
                continue;
            }
            if !ready {
                pending.push((index, true));
                if let Some(calculation) = variable.calculation() {
                    for input in calculation.inputs.iter().rev() {
                        pending.push((plan.indices[&input.variable_id], false));
                    }
                }
                continue;
            }
            let result = if let Some(calculation) = variable.calculation() {
                let inputs = calculation
                    .inputs
                    .iter()
                    .map(|input| {
                        self.values
                            .borrow()
                            .get(&input.variable_id)
                            .expect("dependency was evaluated")
                            .clone()
                            .map_err(|cause| CalculationFailure::Input {
                                name: input.name.clone(),
                                variable_id: input.variable_id.clone(),
                                cause: Arc::new(cause),
                            })
                    })
                    .collect::<Result<Vec<_>, _>>();
                inputs.and_then(|inputs| {
                    self.runtime
                        .evaluate_calculation(variable, &inputs)
                        .map_err(CalculationFailure::Script)
                })
            } else {
                let argument = variable.as_argument().expect("non-calculated variable");
                (self.argument)(argument).and_then(|value| {
                    argument.apply_limits(&value).ok_or_else(|| {
                        CalculationFailure::InvalidArgument(variable.id().to_owned())
                    })
                })
            };
            self.values
                .borrow_mut()
                .insert(variable.id().to_owned(), result);
        }
        self.values
            .borrow()
            .get(id)
            .expect("requested output was evaluated")
            .clone()
    }
}

impl VariableRuntime {
    fn evaluate_calculation(
        &self,
        variable: &SceneVariable,
        inputs: &[ScalarValue],
    ) -> Result<ScalarValue, ScriptError> {
        {
            let cached = self
                .calculations
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            if let Some(previous) = cached
                .get(variable.id())
                .and_then(|cached| cached.iter().find(|previous| previous.inputs == inputs))
            {
                return previous.result.clone();
            }
        }
        // Execute outside the cache lock so consumers do not wait on another script.
        let result = variable
            .calculation()
            .expect("calculation source")
            .evaluate(inputs, &variable.ty());
        let mut all = self
            .calculations
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let cached = all.entry(variable.id().to_owned()).or_default();
        if cached.len() == 8 {
            cached.pop_front();
        }
        cached.push_back(CalculationResult {
            inputs: inputs.to_vec(),
            result: result.clone(),
        });
        result
    }
}

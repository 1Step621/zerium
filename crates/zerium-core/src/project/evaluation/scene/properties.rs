//! Evaluate stored properties, scene variables and animation through one pipeline.
use std::{collections::BTreeMap, sync::Arc};

use crate::{
    project::{
        CalculationDiagnostic, CalculationFailure, EffectInstanceId, SampledProperties, Scalar,
        ScalarAddress, SceneDefinition, TimelineItem,
        animation::RepeatMode,
        evaluation::scene::variables::{SceneEvaluationCache, VariableEvaluator},
        model::scene::AnimationExtension,
    },
    property::{PropertySchema, ScalarSchema, ScalarValue},
    time::Time,
};

/// Evaluated scene variables shared by all connected properties in one sample.
pub(crate) struct SceneBindings<'a> {
    cache: &'a SceneEvaluationCache,
    scene: &'a SceneDefinition,
    evaluation: VariableEvaluator<'a>,
}

impl<'a> SceneBindings<'a> {
    pub(crate) fn new(cache: &'a SceneEvaluationCache, scene: &'a SceneDefinition) -> Self {
        Self {
            cache,
            scene,
            evaluation: cache.evaluator(scene),
        }
    }

    /// Resolve instance arguments only when a child output needs them. Errors
    /// follow the same connection, while previews retain destination fallbacks.
    pub(crate) fn for_instance(
        scene: &'a SceneDefinition,
        instance: &'a TimelineItem,
        time: Option<Time>,
        extension: Option<AnimationExtension>,
        parent: &'a SceneBindings<'_>,
    ) -> Self {
        Self {
            cache: parent.cache,
            scene,
            evaluation: VariableEvaluator::new(parent.cache, scene, move |argument| {
                let schema = argument.input_schema();
                let address = ScalarAddress::single(instance.id(), None, schema.id());
                let mut diagnostics = Vec::new();
                let value = parent
                    .resolve_scalar(
                        instance,
                        &address,
                        schema,
                        time,
                        extension,
                        &mut diagnostics,
                    )
                    .ok_or_else(|| CalculationFailure::MissingArgument(schema.id().to_owned()))?;
                match diagnostics.into_iter().next() {
                    Some(error) => Err(CalculationFailure::Argument(Arc::new(error))),
                    None => Ok(value),
                }
            }),
        }
    }
}

impl SceneBindings<'_> {
    pub(crate) fn resolve_scalar(
        &self,
        item: &TimelineItem,
        address: &ScalarAddress,
        schema: &PropertySchema,
        time: Option<Time>,
        extension: Option<AnimationExtension>,
        diagnostics: &mut Vec<CalculationDiagnostic>,
    ) -> Option<ScalarValue> {
        let scalar = item.scalar(address)?;
        let contract = schema.scalar(address.coord())?;
        Some(self.evaluate_scalar(
            item,
            scalar,
            contract,
            time,
            extension,
            |variable, cause| {
                diagnostics.push(self.binding_diagnostic(address.clone(), variable, cause));
            },
        ))
    }

    pub(crate) fn evaluate_scalar(
        &self,
        item: &TimelineItem,
        scalar: &Scalar,
        contract: &ScalarSchema,
        time: Option<Time>,
        extension: Option<AnimationExtension>,
        report_binding_error: impl FnOnce(&str, CalculationFailure),
    ) -> ScalarValue {
        let evaluated = match scalar {
            Scalar::Constant(value) => return value.clone(),
            Scalar::Animated(track) => {
                let rate = self.scene.document().frame_rate();
                time.and_then(|time| {
                    if let Some(extension) = extension
                        && track.repeat().mode() == RepeatMode::None
                    {
                        extension.evaluate(track, time - Time::from_frame(item.start(), rate), rate)
                    } else {
                        track.evaluate(item.animation_clock(track, rate).local_time_at(time), rate)
                    }
                })
            }
            Scalar::Bound { variable_id, .. } => match self.evaluation.get(variable_id) {
                Ok(value) => Some(value),
                Err(cause) => {
                    report_binding_error(variable_id, cause);
                    None
                }
            },
        };
        evaluated
            .filter(|value| contract.ty().allows(value))
            .and_then(|value| contract.constraints().constrain(&value))
            .unwrap_or_else(|| scalar.initial_value().clone())
    }

    fn binding_diagnostic(
        &self,
        address: ScalarAddress,
        variable_id: &str,
        cause: CalculationFailure,
    ) -> CalculationDiagnostic {
        let variable_label = self
            .scene
            .variable(variable_id)
            .map_or(variable_id, |variable| variable.label());
        CalculationDiagnostic {
            scene_id: self.scene.id(),
            scene_name: self.scene.name().to_owned(),
            variable_id: variable_id.to_owned(),
            variable_label: variable_label.to_owned(),
            address,
            cause,
        }
    }
}

pub(crate) fn resolve_properties(
    bindings: &SceneBindings<'_>,
    source: &TimelineItem,
    effect: Option<EffectInstanceId>,
    properties: &[&PropertySchema],
    time: Option<Time>,
    extension: Option<AnimationExtension>,
    diagnostics: &mut Vec<CalculationDiagnostic>,
) -> Option<SampledProperties> {
    let mut selected = BTreeMap::new();
    let authored = source.property_values(effect)?;
    for property in properties {
        let id: Arc<str> = Arc::from(property.id());
        let values = authored.property(&id)?.map(|coord, scalar| {
            let contract = property
                .scalar(coord)
                .expect("authored coordinate matches schema");
            bindings.evaluate_scalar(
                source,
                scalar,
                contract,
                time,
                extension,
                |variable, cause| {
                    let address = ScalarAddress::new(source.id(), effect, id.clone(), coord);
                    diagnostics.push(bindings.binding_diagnostic(address, variable, cause));
                },
            )
        });
        selected.insert(id, values);
    }
    Some(SampledProperties::new(selected))
}

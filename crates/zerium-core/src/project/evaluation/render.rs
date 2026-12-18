//! Targeted, demand-driven render evaluation. Placement lookup never runs expressions.
use std::{cell::RefCell, collections::HashMap, sync::Arc};

use crate::{
    plugin::PropertyLayout,
    project::{
        CalculationDiagnostic, EffectInstanceId, ItemId, LayerId, SampledProperties,
        SceneDefinition, TimelineItem,
        evaluation::scene::{
            properties::{SceneBindings, resolve_properties},
            runtime_item_id, scene_runtime_namespace,
            variables::SceneEvaluationCache,
        },
        model::{SceneDefinitions, scene::AnimationExtension},
    },
    time::{Frame, FrameRate, Time},
};

/// A stretched item in a composition. Its parent supplies the scene clock and bindings.
#[derive(Debug)]
pub struct RenderPlacement {
    frame_rate: FrameRate,
    path: Arc<[ItemId]>,
    local_layer: LayerId,
    runtime_id: ItemId,
    start: Frame,
    source: TimelineItem,
    playback: crate::media::MediaPlayback,
    extension: Option<AnimationExtension>,
    parent: Option<Arc<RenderPlacement>>,
}

impl RenderPlacement {
    pub fn path(&self) -> &[ItemId] {
        &self.path
    }

    pub fn scope(&self) -> &[ItemId] {
        self.parent.as_ref().map_or(&[], |parent| parent.path())
    }

    pub fn local_layer(&self) -> LayerId {
        self.local_layer
    }

    pub fn runtime_id(&self) -> ItemId {
        self.runtime_id
    }

    pub fn source(&self) -> &TimelineItem {
        &self.source
    }

    pub fn playback(&self) -> crate::media::MediaPlayback {
        self.playback
    }

    pub fn local_time(&self, time: Time) -> Time {
        time - Time::from_frame(self.start, self.frame_rate)
    }

    pub fn global_time(&self, local: Time) -> Time {
        Time::from_frame(self.start, self.frame_rate) + local
    }

    /// An image exists within this item's stretched interval. Parent output
    /// intervals are enforced when their images are composed, not here.
    pub fn contains(&self, time: Time) -> bool {
        let local = self.local_time(time);
        local >= Time::ZERO && local < Time::from_frame(self.source.duration(), self.frame_rate)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RenderPropertyTarget {
    Item,
    Effect(EffectInstanceId),
    /// Only this owner's capture ranges and original-output visibility.
    CaptureTopology {
        effect: Option<EffectInstanceId>,
    },
}

/// Properties sampled for one render target.
pub struct ResolvedRenderProperties {
    values: SampledProperties,
    layout: Option<PropertyLayout>,
    pub diagnostics: Vec<CalculationDiagnostic>,
}

impl ResolvedRenderProperties {
    pub fn values(&self) -> &SampledProperties {
        &self.values
    }

    /// Encode the sample with the layout chosen during evaluation.
    pub fn pack(&self) -> Option<Vec<u8>> {
        self.layout.as_ref()?.pack(&self.values)
    }
}

pub struct RenderEvaluation<'a> {
    cache: &'a SceneEvaluationCache,
    scenes: &'a SceneDefinitions,
    scene: &'a SceneDefinition,
    placements: RefCell<HashMap<Arc<[ItemId]>, Arc<RenderPlacement>>>,
}

impl<'a> RenderEvaluation<'a> {
    pub(crate) fn new(
        cache: &'a SceneEvaluationCache,
        scene: &'a SceneDefinition,
        scenes: &'a SceneDefinitions,
    ) -> Self {
        Self {
            cache,
            scenes,
            scene,
            placements: RefCell::default(),
        }
    }

    pub fn placement(&self, path: &[ItemId]) -> Option<Arc<RenderPlacement>> {
        if let Some(entry) = self.placements.borrow().get(path) {
            return Some(entry.clone());
        }
        let (&id, scope) = path.split_last()?;
        let parent = if scope.is_empty() {
            None
        } else {
            Some(self.placement(scope)?)
        };
        let scene = match &parent {
            Some(parent) => self.scenes.get(&parent.source.scene_id()?)?,
            None => self.scene,
        };
        let document = scene.document();
        if !document.is_item_visible(id) {
            return None;
        }
        let layer = document.item_layer(id)?;
        let mut source = document.item(id)?.clone();
        let extension = parent
            .as_ref()
            .and_then(|parent| scene.stretch(&parent.source).apply(&mut source));
        source.retain_visible_effects();
        let offset = parent.as_ref().map_or(Frame::ZERO, |parent| parent.start);
        let start = offset.saturating_add(source.start());
        let namespace = parent
            .as_ref()
            .map(|parent| scene_runtime_namespace(parent.runtime_id, scene.id()));
        let runtime_id = runtime_item_id(namespace, id);
        let frame_rate = self.scene.document().frame_rate();
        let placement = Arc::new(RenderPlacement {
            frame_rate,
            path: Arc::from(path),
            local_layer: layer,
            runtime_id,
            start,
            playback: source.playback(frame_rate),
            source,
            extension,
            parent,
        });
        self.placements
            .borrow_mut()
            .insert(placement.path.clone(), placement.clone());
        Some(placement)
    }

    /// Enumerate just one composition; ancestors are resolved directly by ID.
    /// Contents can be captured outside this scope's own output interval. A
    /// request for the scene's image checks that interval before composing it.
    pub fn composition(&self, path: &[ItemId], time: Time) -> Option<Vec<Arc<RenderPlacement>>> {
        let ids = if path.is_empty() {
            self.scene.document().active_source_item_ids_at_time(time)
        } else {
            let placement = self.placement(path)?;
            let scene = self.scenes.get(&placement.source.scene_id()?)?;
            scene.active_stretched_item_ids(&placement.source, placement.local_time(time))
        };
        Some(
            ids.into_iter()
                .filter_map(|id| {
                    let mut child_path = path.to_vec();
                    child_path.push(id);
                    let placed = self.placement(&child_path)?;
                    placed.contains(time).then_some(placed)
                })
                .collect(),
        )
    }

    pub fn properties(
        &self,
        path: &[ItemId],
        time: Time,
        target: RenderPropertyTarget,
    ) -> Option<ResolvedRenderProperties> {
        let entry = self.placement(path)?;
        let mut chain = Vec::new();
        let mut current = Some(entry.as_ref());
        while let Some(entry) = current {
            chain.push(entry);
            current = entry.parent.as_deref();
        }
        chain.reverse();
        let bindings = SceneBindings::new(self.cache, self.scene);
        self.resolve_chain(&chain, 0, time, &bindings, target)
    }

    fn resolve_chain(
        &self,
        chain: &[&RenderPlacement],
        index: usize,
        time: Time,
        bindings: &SceneBindings<'_>,
        target: RenderPropertyTarget,
    ) -> Option<ResolvedRenderProperties> {
        let placed = &chain[index];
        let scoped_time = placed
            .parent
            .as_ref()
            .map_or(time, |parent| parent.local_time(time));
        if index + 1 < chain.len() {
            let scene = &self.scenes[&placed.source.scene_id().expect("ancestor is a scene")];
            let child_bindings = SceneBindings::for_instance(
                scene,
                &placed.source,
                Some(scoped_time),
                placed.extension,
                bindings,
            );
            return self.resolve_chain(chain, index + 1, time, &child_bindings, target);
        }
        let source = &placed.source;
        let (effect, layout, properties) = match target {
            RenderPropertyTarget::Item => {
                let layout = source
                    .schema()
                    .and_then(|schema| schema.render())
                    .map(|render| render.property_layout());
                let properties = layout.map_or(&[][..], PropertyLayout::properties);
                (None, layout, properties.iter().collect::<Vec<_>>())
            }
            RenderPropertyTarget::Effect(id) => {
                let layout = source.effect(id)?.schema().property_layout();
                (Some(id), Some(layout), layout.properties().iter().collect())
            }
            RenderPropertyTarget::CaptureTopology { effect } => {
                let (properties, inputs) = match effect {
                    Some(id) => {
                        let schema = source.effect(id)?.schema();
                        (schema.properties(), schema.inputs())
                    }
                    None => source.schema().map_or((&[][..], &[][..]), |schema| {
                        (schema.properties(), schema.inputs())
                    }),
                };
                let mut selected = Vec::new();
                for property in properties {
                    if inputs
                        .iter()
                        .any(|input| input.uses_capture_property(property.id()))
                    {
                        selected.push(property);
                    }
                }
                (effect, None, selected)
            }
        };
        let mut diagnostics = Vec::new();
        // Scene arguments are resolved lazily through child bindings.
        let values = resolve_properties(
            bindings,
            source,
            effect,
            &properties,
            Some(scoped_time),
            placed.extension,
            &mut diagnostics,
        )?;
        Some(ResolvedRenderProperties {
            values,
            layout: layout.cloned(),
            diagnostics,
        })
    }
}

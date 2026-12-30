//! Frame-based audio control, shared by playback, meters, and export.
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, OnceLock},
};

use crate::{
    media::{AudioPlayback, MediaAsset},
    project::{
        AudioCalculationDiagnostic, ItemId, ScalarAddress, SceneId, TimelineSnapshot,
        evaluation::scene::{
            placement::{PlacedItem, WalkMode, walk_scene},
            properties::SceneBindings,
        },
    },
    property::PropertySchema,
    time::{Frame, FrameRate, Time},
};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct AudioClipId {
    pub item_id: ItemId,
    pub input_id: String,
}

/// Static decoder configuration. Gain is evaluated separately at authored frames.
#[derive(Clone, Debug, PartialEq)]
pub struct AudioTimelineSource {
    pub id: AudioClipId,
    pub asset: MediaAsset,
    pub start: Frame,
    pub duration: Frame,
    /// The timing and the pitch of this source.
    pub playback: AudioPlayback,
}

/// A failed connection keeps its authored gain available for preview. Export
/// can report the diagnostic for precisely the stream it is consuming.
#[derive(Clone)]
pub struct EvaluatedAudioGain {
    pub value: f32,
    pub diagnostic: Option<AudioCalculationDiagnostic>,
}

#[derive(Clone)]
pub struct AudioTimelineSnapshot {
    timeline: TimelineSnapshot,
    plan: Arc<OnceLock<AudioPlan>>,
}

/// Both source scheduling and gain evaluation use these same stretched placements.
struct AudioPlan {
    nodes: Vec<AudioNode>,
    sources: Vec<AudioTimelineSource>,
}

struct AudioNode {
    placement: PlacedItem,
    kind: AudioNodeKind,
}

enum AudioNodeKind {
    Scene {
        scene_id: SceneId,
        children: Vec<AudioNode>,
    },
    Source {
        inputs: Vec<GainInput>,
    },
}

struct GainInput {
    id: AudioClipId,
    property: PropertySchema,
}

impl AudioPlan {
    fn build(snapshot: &TimelineSnapshot) -> Self {
        let scene = snapshot.root_scene();
        let bindings = SceneBindings::new(&snapshot.evaluations, scene);
        let mut sources = Vec::new();
        let nodes = walk_scene(
            snapshot.project.scene_definitions(),
            scene,
            WalkMode::AudioPlan,
            &bindings,
            |placement, bindings, children| {
                let kind = if let Some(scene_id) = placement.source.scene_id() {
                    if children.is_empty() {
                        return None;
                    }
                    AudioNodeKind::Scene { scene_id, children }
                } else {
                    let inputs = Self::source_inputs(snapshot, &placement, bindings, &mut sources);
                    if inputs.is_empty() {
                        return None;
                    }
                    AudioNodeKind::Source { inputs }
                };
                Some(AudioNode { placement, kind })
            },
        );
        sources.sort_unstable_by(|a, b| {
            (a.id.item_id.get(), &a.id.input_id).cmp(&(b.id.item_id.get(), &b.id.input_id))
        });
        Self { nodes, sources }
    }

    fn source_inputs(
        snapshot: &TimelineSnapshot,
        placement: &PlacedItem,
        bindings: &SceneBindings<'_>,
        sources: &mut Vec<AudioTimelineSource>,
    ) -> Vec<GainInput> {
        let source = &placement.source;
        let clip = &placement.clip;
        let Some(schema) = source.schema().filter(|schema| !schema.audio().is_empty()) else {
            return Vec::new();
        };
        let runtime_id = placement.runtime_id();
        // Source clocks and preserve-pitch are static by schema. Resolve only
        // decoder inputs; gain and visual properties do not belong here.
        let value = |id: &str| {
            let property = schema.property(id)?;
            let address = ScalarAddress::single(source.id(), None, id);
            bindings.resolve_scalar(source, &address, property, None, None, &mut Vec::new())
        };
        let rate = snapshot.frame_rate();
        let playback = source.playback(rate);
        let span = source
            .source_duration()
            .map(|span| match placement.extension {
                Some(extension) => {
                    span + Time::from_frame(extension.extra, rate) * playback.speed()
                }
                None => span,
            });
        let playback = playback.limit_to_source_span(span);
        let mut inputs = Vec::new();
        for input in schema.audio() {
            let Some(asset) = input.media_source().asset(&snapshot.media_cache, value) else {
                continue;
            };
            let preserve_pitch = value(input.preserve_pitch_property())
                .and_then(|value| value.as_bool())
                .expect("validated preserve pitch");
            let id = AudioClipId {
                item_id: runtime_id,
                input_id: input.id().to_owned(),
            };
            let property = schema
                .property(input.volume_property())
                .expect("validated audio volume")
                .clone();
            inputs.push(GainInput {
                id: id.clone(),
                property,
            });
            sources.push(AudioTimelineSource {
                id,
                asset,
                start: clip.start,
                duration: (clip.end - clip.start).max(Frame::ONE),
                playback: AudioPlayback::new(playback, preserve_pitch),
            });
        }
        inputs
    }
}

impl AudioTimelineSnapshot {
    pub fn same_content(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.timeline.project, &other.timeline.project)
            && Arc::ptr_eq(&self.timeline.media_cache, &other.timeline.media_cache)
            && self.timeline.scene_id == other.timeline.scene_id
    }

    pub fn frame_rate(&self) -> FrameRate {
        self.timeline.frame_rate()
    }

    fn plan(&self) -> &AudioPlan {
        self.plan.get_or_init(|| AudioPlan::build(&self.timeline))
    }

    pub fn sources(&self) -> &[AudioTimelineSource] {
        &self.plan().sources
    }

    /// Evaluate only requested streams at an integer video frame. The mixer
    /// linearly interpolates these control values; scripts never run per sample.
    pub fn gains_at_frame(
        &self,
        frame: Frame,
        requested: &HashSet<AudioClipId>,
    ) -> HashMap<AudioClipId, EvaluatedAudioGain> {
        fn evaluate(
            snapshot: &TimelineSnapshot,
            nodes: &[AudioNode],
            frame: Frame,
            requested: &HashSet<AudioClipId>,
            bindings: &SceneBindings<'_>,
            gains: &mut HashMap<AudioClipId, EvaluatedAudioGain>,
        ) {
            for AudioNode { placement, kind } in nodes {
                if !placement.clip.contains(&frame) {
                    continue;
                }
                let time = Time::from_frame(frame - placement.offset, snapshot.frame_rate());
                match kind {
                    AudioNodeKind::Scene { scene_id, children } => {
                        let scene = snapshot.scene(*scene_id).expect("audio scene exists");
                        let bindings = SceneBindings::for_instance(
                            scene,
                            &placement.source,
                            Some(time),
                            placement.extension,
                            bindings,
                        );
                        evaluate(snapshot, children, frame, requested, &bindings, gains);
                    }
                    AudioNodeKind::Source { inputs } => {
                        for input in inputs {
                            if !requested.contains(&input.id) {
                                continue;
                            }
                            let address = ScalarAddress::single(
                                placement.source.id(),
                                None,
                                input.property.id(),
                            );
                            let mut diagnostics = Vec::new();
                            let value = bindings
                                .resolve_scalar(
                                    &placement.source,
                                    &address,
                                    &input.property,
                                    Some(time),
                                    placement.extension,
                                    &mut diagnostics,
                                )
                                .expect("audio volume belongs to this item")
                                .as_f32()
                                .expect("audio volume is f32")
                                .max(0.);
                            let diagnostic = diagnostics.into_iter().next().map(|error| {
                                AudioCalculationDiagnostic {
                                    frame,
                                    clip: input.id.clone(),
                                    diagnostic: error,
                                }
                            });
                            gains
                                .insert(input.id.clone(), EvaluatedAudioGain { value, diagnostic });
                        }
                    }
                }
            }
        }

        let mut gains = HashMap::new();
        if !requested.is_empty() {
            let bindings =
                SceneBindings::new(&self.timeline.evaluations, self.timeline.root_scene());
            evaluate(
                &self.timeline,
                &self.plan().nodes,
                frame,
                requested,
                &bindings,
                &mut gains,
            );
        }
        gains
    }
}

impl TimelineSnapshot {
    pub fn audio_snapshot(&self) -> AudioTimelineSnapshot {
        AudioTimelineSnapshot {
            timeline: self.clone(),
            plan: Arc::default(),
        }
    }
}

//! File dependencies are resolved independently of rendering and audio controls.
use std::collections::BTreeSet;

use crate::{
    media::{MediaDependency, MediaSource, MediaTarget},
    project::{
        EffectInstanceId, ScalarAddress, SceneDefinition, TimelineItem, TimelineSnapshot,
        evaluation::scene::{
            placement::{WalkMode, walk_scene},
            properties::SceneBindings,
        },
        model::{SceneDefinitions, properties::contract::resolve_property_schema},
    },
};

struct Dependencies<'a> {
    scenes: &'a SceneDefinitions,
    files: BTreeSet<MediaDependency>,
    target: Option<MediaTarget>,
}

impl Dependencies<'_> {
    fn add_sources(
        &mut self,
        item: &TimelineItem,
        effect: Option<EffectInstanceId>,
        sources: Vec<MediaSource<'_>>,
        bindings: &SceneBindings<'_>,
    ) {
        for source in sources {
            if self
                .target
                .is_some_and(|target| target != source.input.target())
            {
                continue;
            }
            let property = resolve_property_schema(self.scenes, item, effect, source.file)
                .expect("validated media file property");
            let address = ScalarAddress::single(item.id(), effect, property.id());
            let value = bindings
                .resolve_scalar(item, &address, property, None, None, &mut Vec::new())
                .expect("media file property belongs to this item");
            if let Some(path) = value.as_file() {
                self.files.insert(MediaDependency {
                    path: path.to_owned(),
                    reader_id: source.reader.to_owned(),
                    target: source.input.target(),
                });
            }
        }
    }

    fn add_item(&mut self, item: &TimelineItem, bindings: &SceneBindings<'_>) {
        if let Some(schema) = item.schema() {
            self.add_sources(item, None, schema.media_sources(), bindings);
        }
        for effect in item.effects() {
            self.add_sources(
                item,
                Some(effect.id()),
                effect.schema().media_sources(),
                bindings,
            );
        }
    }

    fn collect(
        &mut self,
        scene: &SceneDefinition,
        cache: &super::scene::variables::SceneEvaluationCache,
        mode: WalkMode,
    ) {
        let bindings = SceneBindings::new(cache, scene);
        walk_scene::<()>(self.scenes, scene, mode, &bindings, |item, bindings, _| {
            self.add_item(&item.source, bindings);
            None
        });
    }
}

impl TimelineSnapshot {
    /// Visual sources reachable through root instances, and audio sources in
    /// their occupied intervals. Visual sampling can reach beyond an ancestor's
    /// output clip. No visual or gain values are read during file discovery.
    pub fn media_dependencies(&self) -> BTreeSet<MediaDependency> {
        let scene = self.root_scene();
        let mut dependencies = Dependencies {
            scenes: self.project.scene_definitions(),
            files: BTreeSet::new(),
            target: Some(MediaTarget::Visual),
        };
        dependencies.collect(
            scene,
            &self.evaluations,
            WalkMode::Definitions {
                include_hidden: false,
            },
        );
        dependencies.target = Some(MediaTarget::Audio);
        dependencies.collect(scene, &self.evaluations, WalkMode::Occupied);
        dependencies.files
    }

    /// Discover the project's file references, including unused scene defaults
    /// and stored instance arguments, without evaluating unrelated scene calculations.
    pub fn project_media_dependencies(&self) -> BTreeSet<MediaDependency> {
        let mut dependencies = Dependencies {
            scenes: self.project.scene_definitions(),
            files: BTreeSet::new(),
            target: None,
        };
        for scene in self.project.scene_definitions().values() {
            dependencies.collect(
                scene,
                &self.evaluations,
                WalkMode::Definitions {
                    include_hidden: true,
                },
            );
        }
        dependencies.files
    }
}

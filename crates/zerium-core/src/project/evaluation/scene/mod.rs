//! Scene clocks, bindings, traversal, and evaluated scene occurrences.
use uuid::Uuid;

use crate::project::model::{ItemId, SceneId};

pub(crate) mod item;
pub(crate) mod placement;
pub(crate) mod properties;
mod sample;
pub use sample::SampledProperties;
pub(crate) mod variables;

/// Keep authored IDs at the root; nested occurrences derive an ID from their path.
pub(super) fn runtime_item_id(namespace: Option<Uuid>, item_id: ItemId) -> ItemId {
    match namespace {
        Some(namespace) => ItemId::from_uuid(Uuid::new_v5(&namespace, item_id.get().as_bytes())),
        None => item_id,
    }
}

pub(super) fn scene_runtime_namespace(instance: ItemId, scene: SceneId) -> Uuid {
    Uuid::new_v5(&instance.get(), scene.get().as_bytes())
}

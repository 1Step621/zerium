//! Rejected timeline editing commands.
use crate::{
    media::MediaPlaybackError,
    project::{ItemId, ProjectSettingsError, SceneId},
    property::PropertyError,
};
use thiserror::Error;

/// An expected reason why an editor command could not be applied.
///
/// Commands that merely report whether they changed state still return
/// `bool`; commands that can reject valid-looking user input use this type so
/// the UI does not have to guess why they failed.
#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum TimelineEditError {
    #[error("Item '{plugin_id}/{item_id}' was not found")]
    PluginItemNotFound { plugin_id: String, item_id: String },
    #[error("Effect '{plugin_id}/{effect_id}' was not found")]
    PluginEffectNotFound {
        plugin_id: String,
        effect_id: String,
    },
    #[error("Scene {} was not found", .0.get())]
    SceneNotFound(SceneId),
    #[error("Scene reference cycle detected")]
    RecursiveSceneReference,
    #[error("No target item is selected")]
    NothingSelected,
    #[error("Effects require a visual item")]
    NonVisualItem,
    #[error(transparent)]
    InvalidTiming(ProjectSettingsError),
    #[error("Cannot place item at the specified position")]
    PlacementUnavailable,
    #[error("Item {} was not found", .0.get())]
    ItemNotFound(ItemId),
    #[error(transparent)]
    Property(#[from] PropertyError),
    #[error("The value edit is no longer current")]
    StaleEdit,
    #[error("Expected {expected} property values, received {actual}")]
    ValueCount { expected: usize, actual: usize },
    #[error("File type does not match the item input")]
    IncompatibleMedia,
    #[error(transparent)]
    InvalidPlayback(#[from] MediaPlaybackError),
}

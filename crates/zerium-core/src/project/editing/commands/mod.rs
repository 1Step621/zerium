//! Editing, navigation, selection, and preview commands.
//!
//! Commands validate edit targets and coordinate history. Mutable bookkeeping
//! remains owned by `TimelineEditor`.

mod animation;
mod effect;
mod item;
mod property;
mod scene;

pub use self::{
    animation::{AnimationStopEdit, AnimationTrackEdit},
    item::{ItemMoveEdit, ItemResizeEdit},
    property::{AnimationValuePlan, ValueEdit, ValueEditTarget},
};

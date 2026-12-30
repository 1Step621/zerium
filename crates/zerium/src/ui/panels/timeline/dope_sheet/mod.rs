//! Animation marker rendering and key editing in the timeline.
mod interaction;
mod render;

pub(crate) use interaction::{StopKeys, StopSelection};
pub(crate) use render::animation_row;

const STOP_HIT_WIDTH: f32 = 14.;

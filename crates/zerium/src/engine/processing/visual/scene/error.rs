//! Scene rendering, resource, and calculation failures.
use thiserror::Error;
use zerium_core::{
    plugin::BoundsError,
    project::{CalculationDiagnostic, ItemId},
    time::{FrameRate, Time},
};

use crate::engine::input::MediaError;

#[derive(Debug, Clone, Error, PartialEq, Eq)]
pub(crate) enum RenderError {
    #[error(transparent)]
    Input(#[from] MediaError),
    #[error("{owner} bounds: {source}")]
    Bounds {
        owner: String,
        #[source]
        source: BoundsError,
    },
    #[error("{0}")]
    ResourceLimit(String),
    #[error("{0}")]
    Backend(String),
    #[error("At frame {frame} (path {path:?}): {diagnostic}", frame = time.frames(*frame_rate))]
    Calculation {
        frame_rate: FrameRate,
        time: Time,
        path: Vec<ItemId>,
        #[source]
        diagnostic: Box<CalculationDiagnostic>,
    },
}

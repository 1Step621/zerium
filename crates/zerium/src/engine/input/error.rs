//! Media discovery, decoding and frame generation failures.
use thiserror::Error;

#[derive(Debug, Clone, Error, PartialEq, Eq)]
pub(crate) enum MediaError {
    #[error("{0}")]
    Unsupported(String),
    #[error("{0}")]
    InvalidInput(String),
    #[error("{0}")]
    ReaderUnavailable(String),
    #[error("{0}")]
    External(String),
    #[error("{0}")]
    ResourceLimit(String),
    #[error("Operation was cancelled")]
    Cancelled,
}

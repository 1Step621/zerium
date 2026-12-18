//! Media input discovery, decoding, and worker failures.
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
    #[error("Media decoder worker terminated unexpectedly")]
    WorkerStopped,
    #[error("Operation was cancelled")]
    Cancelled,
}

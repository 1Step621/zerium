//! Invalid physical-time values and frame-rate syntax.
use thiserror::Error;

#[derive(Clone, Copy, Debug, Error, PartialEq, Eq)]
#[error("seconds must be finite")]
pub struct TimeError;

#[derive(Clone, Copy, Debug, Error, PartialEq, Eq)]
pub enum FrameRateParseError {
    #[error("Enter the frame rate as a decimal or fraction, such as 30 or 30000/1001")]
    InvalidFormat,
    #[error("Frame rate must be greater than 0")]
    NonPositive,
}

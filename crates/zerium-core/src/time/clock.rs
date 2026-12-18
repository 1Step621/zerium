//! Adapter for the operating system's monotonic clock.
use std::{sync::OnceLock, time::Instant};

use crate::time::Time;

/// Process-local monotonic time, with an arbitrary origin.
pub fn now() -> Time {
    static ORIGIN: OnceLock<Instant> = OnceLock::new();
    Time::from(ORIGIN.get_or_init(Instant::now).elapsed())
}

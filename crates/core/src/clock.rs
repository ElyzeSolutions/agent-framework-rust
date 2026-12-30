//! Time, so that a test can move it.

use std::time::{Instant, SystemTime};

/// Gives the time.
pub trait Clock: Send + Sync {
    /// The steady time. It counts inside one process only.
    fn now(&self) -> Instant;

    /// The time of the calendar. Only stored state uses it.
    fn wall(&self) -> SystemTime;
}

/// The clock of the machine.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Instant {
        Instant::now()
    }

    fn wall(&self) -> SystemTime {
        SystemTime::now()
    }
}

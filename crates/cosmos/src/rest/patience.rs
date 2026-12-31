//! When a request is sent again.

use std::time::Duration;

use crate::{CosmosError, CosmosErrorKind};

const MOST_TRIES: u32 = 10;
const LONGEST_WAIT: Duration = Duration::from_secs(30);
const FIRST_WAIT: Duration = Duration::from_millis(100);
const LONGEST_STEP: Duration = Duration::from_secs(5);

/// What a second request can do.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Repeat {
    /// Nothing bad: it only reads.
    Always,
    /// It can do the work a second time. So it is sent only after an answer that says that nothing happened.
    WhenNothingHappened,
}

/// Counts the tries of one piece of work.
pub(super) struct Patience {
    repeat: Repeat,
    tries: u32,
    waited: Duration,
}

impl Patience {
    pub(super) fn new(repeat: Repeat) -> Self {
        Self {
            repeat,
            tries: 1,
            waited: Duration::ZERO,
        }
    }

    /// Waits before the next try.
    ///
    /// # Errors
    ///
    /// The same error, when another try is not allowed or makes no sense.
    pub(super) async fn after(&mut self, error: CosmosError) -> Result<(), CosmosError> {
        let is_allowed = match error.kind() {
            CosmosErrorKind::Busy | CosmosErrorKind::Moved | CosmosErrorKind::Unreachable => true,
            CosmosErrorKind::Unclear => self.repeat == Repeat::Always,
            _ => false,
        };
        let step = FIRST_WAIT.saturating_mul(1 << (self.tries - 1).min(16));
        let wait = error.retry_after().unwrap_or(step.min(LONGEST_STEP));
        let waited = self.waited.saturating_add(wait);
        if !is_allowed || self.tries >= MOST_TRIES || waited > LONGEST_WAIT {
            return Err(error);
        }
        self.tries += 1;
        self.waited = waited;
        tokio::time::sleep(wait).await;
        Ok(())
    }
}

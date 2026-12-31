//! One try of a request.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::ChatClient;
use agent_framework_core::types::Error;

/// One try of a request at one client.
#[derive(Clone)]
#[non_exhaustive]
pub struct Attempt {
    /// The client of this try.
    pub client: Arc<dyn ChatClient>,
    /// Why it failed. After a stop it has the kind `Cancelled`.
    pub error: Option<Error>,
    /// How long the client worked. The time that the reader needed for the updates does not count.
    pub duration: Duration,
    /// How long the client worked before its first update. There is none when it gave no update.
    pub time_to_first_update: Option<Duration>,
}

impl Attempt {
    /// The client gave its whole answer.
    #[must_use]
    pub const fn is_complete(&self) -> bool {
        self.error.is_none()
    }

    /// The reader has a part of the answer already, so no other client can take over.
    #[must_use]
    pub const fn has_output(&self) -> bool {
        self.time_to_first_update.is_some()
    }
}

impl fmt::Debug for Attempt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Attempt")
            .field("provider", &self.client.info().provider)
            .field("error", &self.error)
            .field("duration", &self.duration)
            .field("time_to_first_update", &self.time_to_first_update)
            .finish()
    }
}

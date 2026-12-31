//! What the program can read of a tool that failed.

use std::fmt;

use agent_framework_core::types::JsonMap;

/// The whole result of a tool that says that it failed, as the server gave it.
///
/// It is a detail of the error, for the program only: `error.detail::<FailedResult>()`. The model gets the text of the error at most, and a
/// `Debug` text does not have the result. In a run the result has no `_meta` when that is larger than
/// [`McpServerBuilder::max_host_payload_bytes`](crate::McpServerBuilder::max_host_payload_bytes).
#[derive(Clone, PartialEq)]
pub struct FailedResult(JsonMap);

impl FailedResult {
    pub(crate) const fn new(result: JsonMap) -> Self {
        Self(result)
    }

    /// The result as JSON of the protocol.
    #[must_use]
    pub const fn json(&self) -> &JsonMap {
        &self.0
    }
}

impl fmt::Debug for FailedResult {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FailedResult").finish_non_exhaustive()
    }
}

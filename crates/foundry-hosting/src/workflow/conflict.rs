//! Another request, or an older one, has the state of the workflow.

use std::fmt;

use agent_framework_core::types::{Error, ErrorKind};

use crate::StoreError;

pub(super) const ADVANCED: &str =
    "Another request advanced this workflow. Reload its current response or start a fresh lineage.";
pub(super) const BLOCKED: &str = "This workflow turn was interrupted or failed; start a fresh workflow lineage to avoid replaying effects.";

/// Why the saved state of a workflow does not take a turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ConflictKind {
    /// Another request was faster, or still works. The caller can read the state again.
    Advanced,
    /// The caller must send another request: the state that it names is old, or the workflow is another one now.
    Continuation,
    /// A turn stopped in the middle. Nobody knows which effects it had, so the conversation ends here.
    Blocked,
}

/// The saved state of a workflow does not take this turn. The caller may read the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkflowConflict {
    kind: ConflictKind,
    message: &'static str,
}

impl WorkflowConflict {
    pub(super) const fn advanced() -> Self {
        Self::new(ConflictKind::Advanced, ADVANCED)
    }

    pub(super) const fn blocked() -> Self {
        Self::new(ConflictKind::Blocked, BLOCKED)
    }

    pub(super) const fn new(kind: ConflictKind, message: &'static str) -> Self {
        Self { kind, message }
    }

    /// Why.
    #[must_use]
    pub const fn kind(self) -> ConflictKind {
        self.kind
    }

    /// The text for the caller.
    #[must_use]
    pub const fn message(self) -> &'static str {
        self.message
    }

    /// Finds a conflict in an error.
    #[must_use]
    pub fn find(error: &Error) -> Option<Self> {
        std::error::Error::source(error)?.downcast_ref().copied()
    }
}

impl fmt::Display for WorkflowConflict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message)
    }
}

impl std::error::Error for WorkflowConflict {}

impl From<WorkflowConflict> for Error {
    fn from(conflict: WorkflowConflict) -> Self {
        Self::new(ErrorKind::Storage, conflict.message).with_source(conflict)
    }
}

/// The error of a write under a condition. The text of the store never goes to the caller.
pub(super) fn of_write(error: StoreError) -> Error {
    if error.is_conflict() {
        WorkflowConflict::advanced().into()
    } else {
        error.into()
    }
}

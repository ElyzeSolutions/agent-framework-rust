//! Where a conversation is kept.

use std::fmt::Write as _;
use std::sync::Arc;

use agent_framework_core::types::{Error, ErrorKind, Letters, Result, spaced_json};
use sha2::{Digest, Sha256};

/// The start of ids that this crate makes.
const OWN: &str = "ag-ui:v1:";

/// A conversation, and who can see it.
///
/// The id of the thread comes from the client. It is no permission. The scope comes from the server, for example the id
/// of the tenant and of the person, and it is a part of the key everywhere.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ThreadKey {
    scope: Arc<str>,
    thread: Arc<str>,
}

impl ThreadKey {
    /// The key of a thread in a scope.
    ///
    /// # Errors
    ///
    /// One of them is empty.
    pub fn new(scope: impl Into<Arc<str>>, thread: impl Into<Arc<str>>) -> Result<Self> {
        let key = Self {
            scope: scope.into(),
            thread: thread.into(),
        };
        for (name, value) in [("scope", &key.scope), ("thread_id", &key.thread)] {
            if value.is_empty() {
                let text = format!("{name} must be a non-empty string.");
                return Err(Error::new(ErrorKind::InvalidValue, text));
            }
        }
        Ok(key)
    }

    /// Who can see the thread.
    #[must_use]
    pub fn scope(&self) -> &str {
        &self.scope
    }

    /// The id of the thread.
    #[must_use]
    pub fn thread(&self) -> &str {
        &self.thread
    }
}

/// The id of the session of the agent for a thread.
///
/// With a scope it is a hash of both, so two tenants with the same thread id never share a session. Without a scope it
/// is the id of the thread. A client cannot name a hashed id: such an id is hashed again.
#[must_use]
pub fn session_id(scope: Option<&str>, thread_id: &str) -> String {
    // Python hashes the shortest JSON with escaped letters. Both versions must find the same session.
    let quoted = |text: &str| spaced_json(&text.into(), Letters::Ascii, false);
    let thread = quoted(thread_id);
    let (kind, text) = match scope {
        Some(scope) => (
            "scoped",
            format!("[1,\"scoped\",{},{thread}]", quoted(scope)),
        ),
        None if thread_id.starts_with(OWN) => ("unscoped", format!("[1,\"unscoped\",{thread}]")),
        None => return thread_id.to_owned(),
    };
    let hash = Sha256::digest(text.as_bytes());
    let start = format!("{OWN}{kind}:");
    hash.iter().fold(start, |mut id, byte| {
        // Writing to a string cannot fail.
        let _ = write!(id, "{byte:02x}");
        id
    })
}

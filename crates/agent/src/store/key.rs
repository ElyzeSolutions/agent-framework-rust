//! The key of a session.

use std::collections::BTreeMap;

use agent_framework_core::types::{Error, ErrorKind, Result};

/// The key of a session in a store: an id, and the owners of the session.
///
/// Each owner is a part of the key. So a person who guesses the id of another person finds nothing. Take the owner from the sign-in,
/// never from the request.
///
/// ```
/// use agent_framework_agent::SessionKey;
///
/// # fn main() -> agent_framework_core::types::Result<()> {
/// let ana = SessionKey::new("chat-1")?.with("user", "ana")?;
/// let ben = SessionKey::new("chat-1")?.with("user", "ben")?;
/// assert_ne!(ana, ben);
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SessionKey {
    session_id: String,
    owners: BTreeMap<String, String>,
}

impl SessionKey {
    /// A key with an id only.
    ///
    /// # Errors
    ///
    /// The id is empty.
    pub fn new(session_id: impl Into<String>) -> Result<Self> {
        let session_id = session_id.into();
        if session_id.is_empty() {
            return Err(invalid("session_id must be a non-empty string"));
        }
        Ok(Self {
            session_id,
            owners: BTreeMap::new(),
        })
    }

    /// Adds an owner, for example `("user", id)` or `("agent", id)`. The order does not count. The same name again replaces the
    /// value.
    ///
    /// # Errors
    ///
    /// The name or the value is blank. A missing user id would else give all these people one key.
    pub fn with(mut self, name: impl Into<String>, value: impl Into<String>) -> Result<Self> {
        let (name, value) = (name.into(), value.into());
        if name.trim().is_empty() || value.trim().is_empty() {
            return Err(invalid(
                "The name and the value of an owner must not be blank.",
            ));
        }
        self.owners.insert(name, value);
        Ok(self)
    }

    /// The id.
    #[must_use]
    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    /// The owners by their names, in the order of the names.
    #[must_use]
    pub fn owners(&self) -> &BTreeMap<String, String> {
        &self.owners
    }
}

fn invalid(text: &str) -> Error {
    Error::new(ErrorKind::InvalidValue, text)
}

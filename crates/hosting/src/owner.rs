//! Who a session or an answer belongs to.

use std::fmt;
use std::sync::Arc;

use agent_framework_core::types::{Error, ErrorKind, Result};
use sha2::{Digest as _, Sha256};

/// The person or the program that sends a request. Sessions, answers and conversations belong to it.
///
/// Take the id from the sign-in, never from a field that the caller can write. It must be the same for each request of a person, and no
/// other person may have it: a display name or a mail address is not good enough.
///
/// `Debug` does not show the id.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Owner(Arc<str>);

impl Owner {
    /// An owner with this id.
    ///
    /// # Errors
    ///
    /// The id is blank. All people without an id would else be one owner.
    pub fn new(id: impl Into<Arc<str>>) -> Result<Self> {
        let id = id.into();
        if id.trim().is_empty() {
            return Err(invalid("owner must be a non-empty string."));
        }
        Ok(Self(id))
    }

    /// The id.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub(crate) fn into_text(self) -> Arc<str> {
        self.0
    }
}

impl fmt::Debug for Owner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Owner")
    }
}

/// One key for the session of an owner: 64 hexadecimal letters. It is the same key as in Python.
///
/// Everybody who has the id of a session could go on with it. With this key, the same id of another owner is another session.
///
/// The key shows neither value, but it is no secret: who can guess both values can make the key.
///
/// # Errors
///
/// The owner or the id is empty.
pub fn scoped_session_key(owner: &str, session_id: &str) -> Result<String> {
    if owner.is_empty() {
        return Err(invalid("owner must be a non-empty string."));
    }
    if session_id.is_empty() {
        return Err(invalid("session_id must be a non-empty string."));
    }
    hash_of(&[owner, session_id])
}

/// The hash of a JSON list, so that `a:b` and `c` differ from `a` and `b:c`.
pub(crate) fn hash_of(parts: &[&str]) -> Result<String> {
    use std::fmt::Write as _;

    let digest = Sha256::digest(serde_json::to_vec(parts)?);
    let mut text = String::with_capacity(64);
    for byte in digest {
        // A `String` takes each text.
        let _ = write!(text, "{byte:02x}");
    }
    Ok(text)
}

fn invalid(text: &str) -> Error {
    Error::new(ErrorKind::InvalidValue, text)
}

//! Where the program keeps the tokens.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Mutex, PoisonError};

use agent_framework_core::BoxFuture;
use agent_framework_core::types::Result;
use sha2::{Digest as _, Sha256};

/// Keeps the sign-ins of all persons. The program brings it, for example with the keychain of the computer or with a vault.
///
/// Each value is a secret: it has tokens that work without the person. Encrypt it, and do not write it to a log. A key has only letters, digits
/// and `-`, and does not show whose value it is.
///
/// [`load`](Self::load) is asked for each call of the program, so a slow store needs a cache.
pub trait TokenStore: Send + Sync {
    /// The value of this key.
    ///
    /// # Errors
    ///
    /// The store cannot answer. The call of the program ends with this error.
    fn load<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<Option<String>>>;

    /// Keeps a value in place of the old one. When it returns, a load must give the new value: a server can take each refresh token only once.
    ///
    /// # Errors
    ///
    /// The value is not in the store.
    fn save<'a>(&'a self, key: &'a str, value: &'a str) -> BoxFuture<'a, Result<()>>;

    /// Takes a value away. It is no error when there is none.
    ///
    /// # Errors
    ///
    /// The value can still be in the store.
    fn remove<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<()>>;
}

/// Keeps the sign-ins in the memory of the process. After a restart each person signs in again.
#[derive(Default)]
pub struct MemoryStore(Mutex<HashMap<String, String>>);

impl MemoryStore {
    /// An empty store.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

/// Without the values.
impl fmt::Debug for MemoryStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MemoryStore").finish_non_exhaustive()
    }
}

impl TokenStore for MemoryStore {
    fn load<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<Option<String>>> {
        let values = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let value = values.get(key).cloned();
        Box::pin(async { Ok(value) })
    }

    fn save<'a>(&'a self, key: &'a str, value: &'a str) -> BoxFuture<'a, Result<()>> {
        let mut values = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        values.insert(key.to_owned(), value.to_owned());
        Box::pin(async { Ok(()) })
    }

    fn remove<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<()>> {
        let mut values = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        values.remove(key);
        Box::pin(async { Ok(()) })
    }
}

/// The key of a value. The parts are not readable in it, and two different lists of parts have two keys.
pub(super) fn key(kind: &str, parts: &[&str]) -> String {
    let mut hash = Sha256::new();
    for part in parts {
        hash.update((part.len() as u64).to_be_bytes());
        hash.update(part);
    }
    let hash = hash.finalize();
    let hash = hash.iter().fold(String::new(), |mut text, byte| {
        for half in [byte >> 4, byte & 15] {
            text.extend(char::from_digit(half.into(), 16));
        }
        text
    });
    format!("mcp-{kind}-{hash}")
}

#[cfg(test)]
mod tests {
    use super::key;

    #[test]
    fn a_key_is_only_for_its_parts() {
        let first = key("person", &["https://a.example", "ada"]);
        assert_eq!(first, key("person", &["https://a.example", "ada"]));
        assert_ne!(first, key("person", &["https://a.examplea", "da"]));
        assert_ne!(first, key("client", &["https://a.example", "ada"]));
        assert_eq!(first.len(), "mcp-person-".len() + 64);
        let is_plain = |sign: char| sign.is_ascii_alphanumeric() || sign == '-';
        assert!(
            first.chars().all(is_plain) && !first.contains("ada"),
            "{first}"
        );
    }
}

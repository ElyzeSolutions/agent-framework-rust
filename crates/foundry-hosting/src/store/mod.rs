//! The state store of the service: small JSON values with names, and a check that nobody else changed them.

mod http;
mod local;
mod memory;
mod storage;

use std::fmt;
use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{Error, ErrorKind, JsonMap};

pub use http::HttpStateStores;
pub use local::LocalStateStores;
pub use memory::MemoryStateStores;
pub use storage::{ProjectStorage, StorageRequest};

use crate::CallId;

/// The result of a request to a store.
pub type StoreResult<T> = Result<T, StoreError>;

/// Opens stores by their names.
///
/// The name is the border between two states. The hosts put the user and the sandbox into it, see
/// [`RequestScope::storage_key`](crate::RequestScope::storage_key).
pub trait StateStores: Send + Sync {
    /// Opens a store, and makes it when it is not there. The service also separates the values of its users.
    fn open<'a>(
        &'a self,
        name: &'a str,
        call: Option<&'a CallId>,
    ) -> BoxFuture<'a, StoreResult<Arc<dyn StateStore>>>;
}

/// One store with JSON objects.
///
/// Each value has a mark, the `ETag`. It changes with each write, so a writer can say which state it knows. Two requests that write at
/// the same time never mix: one of them gets an error.
///
/// `call` is the call of the request, and never a kept one: the service finds the user with it.
pub trait StateStore: Send + Sync {
    /// Reads a value. A key that nobody wrote gives nothing.
    fn get<'a>(
        &'a self,
        key: &'a str,
        call: Option<&'a CallId>,
    ) -> BoxFuture<'a, StoreResult<Option<StateItem>>>;

    /// Writes a value and gives its new mark.
    fn put<'a>(
        &'a self,
        key: &'a str,
        value: JsonMap,
        rule: WriteRule<'a>,
        call: Option<&'a CallId>,
    ) -> BoxFuture<'a, StoreResult<String>>;

    /// Removes a value, with `etag` only when it still has this mark. False when there was none.
    fn delete<'a>(
        &'a self,
        key: &'a str,
        etag: Option<&'a str>,
        call: Option<&'a CallId>,
    ) -> BoxFuture<'a, StoreResult<bool>>;

    /// Some keys, the newest first. `after` is the end of the page before.
    fn keys<'a>(
        &'a self,
        after: Option<&'a str>,
        call: Option<&'a CallId>,
    ) -> BoxFuture<'a, StoreResult<KeyPage>>;
}

/// When a write counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum WriteRule<'a> {
    /// Always.
    Always,
    /// Only when nobody wrote this key before.
    New,
    /// Only when the value still has this mark.
    Same(&'a str),
}

/// A value of a store.
#[derive(Clone, PartialEq)]
#[non_exhaustive]
pub struct StateItem {
    /// The value.
    pub value: JsonMap,
    /// The mark of this state of the value.
    pub etag: String,
}

impl StateItem {
    /// A value with its version in the store.
    #[must_use]
    pub fn new(value: JsonMap, etag: impl Into<String>) -> Self {
        Self {
            value,
            etag: etag.into(),
        }
    }
}

/// The value is the state of a person.
impl fmt::Debug for StateItem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StateItem")
            .field("etag", &self.etag)
            .finish_non_exhaustive()
    }
}

/// A part of the keys of a store.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KeyPage {
    /// The keys.
    pub keys: Vec<String>,
    /// Where the next page starts. There is none when this is the last page.
    pub next: Option<String>,
}

/// What went wrong in a store.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum StoreErrorKind {
    /// The store or the value is not there.
    NotFound,
    /// Somebody wrote this key before.
    Exists,
    /// The value has another mark than the writer knows.
    Changed,
    /// The service does not take the request.
    Invalid,
    /// The service or the way to it has a problem.
    Unavailable,
}

/// An error of a store. The log can have its text, a caller of the host never gets it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreError {
    kind: StoreErrorKind,
    message: String,
}

impl StoreError {
    /// An error of this kind. The text must have no part of a value.
    pub fn new(kind: StoreErrorKind, message: impl Into<String>) -> Self {
        let message = message.into();
        Self { kind, message }
    }

    /// What went wrong.
    #[must_use]
    pub const fn kind(&self) -> StoreErrorKind {
        self.kind
    }

    /// True when another writer was faster.
    #[must_use]
    pub const fn is_conflict(&self) -> bool {
        matches!(self.kind, StoreErrorKind::Exists | StoreErrorKind::Changed)
    }
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for StoreError {}

impl From<StoreError> for Error {
    fn from(error: StoreError) -> Self {
        Self::new(ErrorKind::Storage, error.message.clone()).with_source(error)
    }
}

/// A key that a store can take.
fn check_key(key: &str) -> StoreResult<()> {
    if key.is_empty() {
        let text = "key must be a non-empty string";
        return Err(StoreError::new(StoreErrorKind::Invalid, text));
    }
    Ok(())
}

/// Follows the rule for a value that has the mark `current` now.
fn check_rule(current: Option<&str>, rule: WriteRule<'_>) -> StoreResult<()> {
    match rule {
        WriteRule::New if current.is_some() => {
            let text = "The state store has this item already.";
            Err(StoreError::new(StoreErrorKind::Exists, text))
        }
        WriteRule::Same(etag) if current != Some(etag) => {
            let text = "Another request changed this item of the state store.";
            Err(StoreError::new(StoreErrorKind::Changed, text))
        }
        _ => Ok(()),
    }
}

/// The rule for a deletion. A value that is gone already is no conflict.
fn check_delete(current: Option<&str>, etag: Option<&str>) -> StoreResult<()> {
    match (current, etag) {
        (Some(_), Some(etag)) => check_rule(current, WriteRule::Same(etag)),
        _ => Ok(()),
    }
}

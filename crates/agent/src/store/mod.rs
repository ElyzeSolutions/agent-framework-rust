//! Where sessions live between runs.

mod file;
mod key;
mod memory;
mod snapshot;

use std::sync::Arc;

use agent_framework_core::types::Result;
use agent_framework_core::{BoxFuture, Session};

pub use file::FileSessionStore;
pub use key::SessionKey;
pub use memory::MemorySessionStore;

/// Keeps sessions between runs.
///
/// Save the session after each run, also after one that failed: it can hold the results of tools that ran. The stores of this
/// crate do not stop two processes that save the same session: the last one wins. A store can refuse the second save as an error.
pub trait SessionStore: Send + Sync {
    /// Reads a session. It is a copy: a change of it does not change the store.
    fn load<'a>(&'a self, key: &'a SessionKey) -> BoxFuture<'a, Result<Option<Session>>>;

    /// Saves a copy of a session. It takes the place of the one with the same key.
    fn save<'a>(&'a self, key: &'a SessionKey, session: &'a Session) -> BoxFuture<'a, Result<()>>;

    /// Removes a session. A key that is not there does nothing.
    fn delete<'a>(&'a self, key: &'a SessionKey) -> BoxFuture<'a, Result<()>>;

    /// Reads a session, or starts a new one.
    ///
    /// The new session has an id of its own, not the one of the key. Histories use the id of the session: two people whose keys have
    /// the same id would else share one history.
    fn load_or_new<'a>(&'a self, key: &'a SessionKey) -> BoxFuture<'a, Result<Session>> {
        Box::pin(async move { Ok(self.load(key).await?.unwrap_or_default()) })
    }
}

/// A shared store is a store too. A store around it can change one call and pass the others on.
#[deny(clippy::missing_trait_methods)]
impl<S: SessionStore + ?Sized> SessionStore for Arc<S> {
    fn load<'a>(&'a self, key: &'a SessionKey) -> BoxFuture<'a, Result<Option<Session>>> {
        (**self).load(key)
    }

    fn save<'a>(&'a self, key: &'a SessionKey, session: &'a Session) -> BoxFuture<'a, Result<()>> {
        (**self).save(key, session)
    }

    fn delete<'a>(&'a self, key: &'a SessionKey) -> BoxFuture<'a, Result<()>> {
        (**self).delete(key)
    }

    fn load_or_new<'a>(&'a self, key: &'a SessionKey) -> BoxFuture<'a, Result<Session>> {
        (**self).load_or_new(key)
    }
}

//! Sessions in this process.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use agent_framework_core::telemetry::{features, mark_feature_used};
use agent_framework_core::types::Result;
use agent_framework_core::{BoxFuture, Session};
use serde::Deserialize;
use serde_json::Value;

use super::{SessionKey, SessionStore};

/// Keeps sessions in memory until the process ends. Nothing is ever removed by itself.
///
/// It keeps their JSON. So nobody shares a value with the store, and a value without a JSON form is an error here too, not only later
/// with a store on a disk.
#[derive(Debug, Default)]
pub struct MemorySessionStore(Mutex<HashMap<SessionKey, Value>>);

impl MemorySessionStore {
    /// An empty store.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<SessionKey, Value>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn put(&self, key: &SessionKey, session: &Session) -> Result<()> {
        let json = serde_json::to_value(session)?;
        self.lock().insert(key.clone(), json);
        Ok(())
    }

    fn get(&self, key: &SessionKey) -> Result<Option<Session>> {
        let session = self.lock().get(key).map(Session::deserialize).transpose();
        Ok(session?)
    }
}

impl SessionStore for MemorySessionStore {
    fn load<'a>(&'a self, key: &'a SessionKey) -> BoxFuture<'a, Result<Option<Session>>> {
        mark_feature_used(features::SESSION_STORE);
        Box::pin(std::future::ready(self.get(key)))
    }

    fn save<'a>(&'a self, key: &'a SessionKey, session: &'a Session) -> BoxFuture<'a, Result<()>> {
        mark_feature_used(features::SESSION_STORE);
        Box::pin(std::future::ready(self.put(key, session)))
    }

    fn delete<'a>(&'a self, key: &'a SessionKey) -> BoxFuture<'a, Result<()>> {
        mark_feature_used(features::SESSION_STORE);
        self.lock().remove(key);
        Box::pin(std::future::ready(Ok(())))
    }
}

//! Sessions of agents in the state store of the service.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};

use agent_framework_agent::{SessionKey, SessionStore};
use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_core::{BoxFuture, Session};
use serde_json::Value;

use crate::config::wrong;
use crate::hash::short_sha256;
use crate::store::{StateItem, StateStore, StateStores, WriteRule};
use crate::{CallId, RequestContext, RequestScope, SessionConflict};

const ROOT: &str = "agent_sessions";

/// The name of the store for one scope. It shows neither the user nor the sandbox.
pub(crate) fn store_name(
    root: &str,
    scope: Option<&RequestScope>,
    context_id: Option<&str>,
) -> String {
    let Some(scope) = scope else {
        return match context_id {
            Some(id) => format!("{root}/{id}"),
            None => root.to_owned(),
        };
    };
    let name = format!("{root}/v2/{}", scope.storage_key());
    match context_id {
        Some(id) => format!("{name}/{}", short_sha256(id.as_bytes())),
        None => name,
    }
}

/// Gives the sessions for one request.
///
/// A host asks for each request, because the rights of the request go to the service with each call. For a store of your own use
/// [`SharedSessions`].
pub trait SessionStores: Send + Sync {
    /// The sessions of this scope. On your own machine there can be no scope.
    fn for_request(
        &self,
        scope: Option<&RequestScope>,
        context: &RequestContext,
    ) -> Arc<dyn SessionStore>;
}

/// Gives a [`FoundrySessionStore`] for each request.
#[derive(Clone)]
pub struct FoundrySessions {
    stores: Arc<dyn StateStores>,
    name: Arc<str>,
}

impl fmt::Debug for FoundrySessions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut debug = f.debug_struct("FoundrySessions");
        debug.field("name", &self.name).finish_non_exhaustive()
    }
}

impl FoundrySessions {
    /// Keeps sessions in these stores.
    #[must_use]
    pub fn new(stores: Arc<dyn StateStores>) -> Self {
        Self {
            stores,
            name: ROOT.into(),
        }
    }

    /// Uses another name than `agent_sessions`.
    ///
    /// # Errors
    ///
    /// The name is blank.
    pub fn with_name(mut self, name: &str) -> Result<Self> {
        self.name = checked(name)?;
        Ok(self)
    }
}

impl SessionStores for FoundrySessions {
    fn for_request(
        &self,
        scope: Option<&RequestScope>,
        context: &RequestContext,
    ) -> Arc<dyn SessionStore> {
        Arc::new(FoundrySessionStore {
            stores: Arc::clone(&self.stores),
            name: store_name(&self.name, scope, None),
            has_scope: scope.is_some(),
            call: context.call_id.clone(),
            known: Mutex::default(),
        })
    }
}

fn checked(name: &str) -> Result<Arc<str>> {
    if name.trim().is_empty() {
        return Err(wrong("store_name must be a non-empty string"));
    }
    Ok(name.into())
}

/// One store of your own for all requests.
///
/// The key of each session has the owners `user` and `sandbox` in the service, so two users never share a session. The store must use
/// the whole key.
#[derive(Clone)]
pub struct SharedSessions(pub Arc<dyn SessionStore>);

impl fmt::Debug for SharedSessions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SharedSessions")
    }
}

impl SessionStores for SharedSessions {
    fn for_request(&self, _: Option<&RequestScope>, _: &RequestContext) -> Arc<dyn SessionStore> {
        Arc::clone(&self.0)
    }
}

/// The key of a session with the owners `sandbox` and `user`. A store of the service has them in its name already, but a store of the
/// program needs them.
///
/// # Errors
///
/// The id is empty.
pub fn session_key(scope: Option<&RequestScope>, id: &str) -> Result<SessionKey> {
    let key = SessionKey::new(id)?;
    let Some(scope) = scope else {
        return Ok(key);
    };
    let key = key.with("sandbox", scope.session_id())?;
    match scope.user_id() {
        Some(user) if !user.trim().is_empty() => key.with("user", user),
        _ => Ok(key),
    }
}

/// The sessions of one request in the state store of the service.
///
/// It remembers the mark of each session that it read. A save works only when nobody else saved in between; else it fails with
/// [`SessionConflict`]. So use a new one for each request.
pub struct FoundrySessionStore {
    stores: Arc<dyn StateStores>,
    name: String,
    has_scope: bool,
    call: Option<CallId>,
    /// What this request saw, by the ids of the sessions.
    known: Mutex<HashMap<String, Seen>>,
}

/// A session at the last look.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Seen {
    Missing,
    /// With this mark.
    There(String),
}

impl fmt::Debug for FoundrySessionStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("FoundrySessionStore")
    }
}

impl FoundrySessionStore {
    /// The sessions without a scope, for a program on your own machine.
    #[must_use]
    pub fn new(stores: Arc<dyn StateStores>, call: Option<CallId>) -> Self {
        Self {
            stores,
            name: ROOT.to_owned(),
            has_scope: false,
            call,
            known: Mutex::default(),
        }
    }

    async fn open(&self) -> Result<Arc<dyn StateStore>> {
        Ok(self.stores.open(&self.name, self.call.as_ref()).await?)
    }

    fn remember(&self, id: &str, seen: Seen) {
        let mut known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
        known.insert(id.to_owned(), seen);
    }

    fn mark(&self, id: &str) -> Option<Seen> {
        let known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
        known.get(id).cloned()
    }
}

fn damaged(text: &str) -> Error {
    Error::new(ErrorKind::Storage, text)
}

/// A session of a store. The text of a parser can have a part of the conversation, so it goes nowhere.
fn read(item: StateItem) -> Result<Session> {
    serde_json::from_value(Value::Object(item.value))
        .map_err(|_| damaged("A stored agent session has not the expected form."))
}

fn write(session: &Session) -> Result<JsonMap> {
    match serde_json::to_value(session) {
        Ok(Value::Object(map)) => Ok(map),
        Ok(_) => Err(damaged("An agent session has no JSON object as its form.")),
        Err(error) => Err(damaged(&format!(
            "An agent session has no JSON form: {error}"
        ))),
    }
}

impl SessionStore for FoundrySessionStore {
    fn load<'a>(&'a self, key: &'a SessionKey) -> BoxFuture<'a, Result<Option<Session>>> {
        Box::pin(async move {
            let id = key.session_id();
            let store = self.open().await?;
            let Some(item) = store.get(id, self.call.as_ref()).await? else {
                self.remember(id, Seen::Missing);
                return Ok(None);
            };
            if item.etag.is_empty() {
                return Err(damaged(
                    "Foundry agent session storage returned a loaded session without an ETag.",
                ));
            }
            let etag = item.etag.clone();
            let session = read(item)?;
            self.remember(id, Seen::There(etag));
            Ok(Some(session))
        })
    }

    fn save<'a>(&'a self, key: &'a SessionKey, session: &'a Session) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            let id = key.session_id();
            let value = write(session)?;
            let known = self.mark(id);
            let rule = match &known {
                Some(Seen::There(etag)) => WriteRule::Same(etag),
                Some(Seen::Missing) => WriteRule::New,
                // With a scope a blind write could take the place of a session that nobody read.
                None if self.has_scope => WriteRule::New,
                None => WriteRule::Always,
            };
            let store = self.open().await?;
            let saved = store.put(id, value, rule, self.call.as_ref()).await;
            let etag = saved.map_err(|error| {
                if error.is_conflict() {
                    SessionConflict.into()
                } else {
                    Error::from(error)
                }
            })?;
            if etag.is_empty() {
                return Err(damaged(
                    "Foundry agent session storage did not return an ETag after saving.",
                ));
            }
            self.remember(id, Seen::There(etag));
            Ok(())
        })
    }

    fn delete<'a>(&'a self, key: &'a SessionKey) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            let id = key.session_id();
            let store = self.open().await?;
            if !store.delete(id, None, self.call.as_ref()).await? {
                // A caller can write the id, so the log does not get it.
                tracing::debug!(
                    "There is no such agent session in the state store, so nothing is deleted."
                );
            }
            let mut known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
            known.remove(id);
            Ok(())
        })
    }
}

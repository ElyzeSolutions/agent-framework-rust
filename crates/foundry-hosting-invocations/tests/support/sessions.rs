//! A store for sessions that a test can break.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_framework_agent::{SessionKey, SessionStore};
use agent_framework_core::types::{Error, Result};
use agent_framework_core::{BoxFuture, Session};
use agent_framework_foundry_hosting::{RequestContext, RequestScope, SessionStores};
use agent_framework_testkit::in_time;
use serde_json::Value;

/// Waits until something is true.
pub(crate) async fn until(is_true: impl Fn() -> bool) {
    in_time(async {
        while !is_true() {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    })
    .await;
}

/// Sessions of a program in the memory. A save can break, and it can wait. A clone is the same store.
#[derive(Clone, Default)]
pub(crate) struct Sessions(Arc<Inner>);

#[derive(Default)]
struct Inner {
    items: Mutex<BTreeMap<String, Value>>,
    saved: Mutex<Vec<(String, Value)>>,
    loads: Mutex<Vec<String>>,
    contexts: Mutex<Vec<RequestContext>>,
    faults: Mutex<Faults>,
}

#[derive(Default)]
struct Faults {
    load: Option<Error>,
    save: Option<Error>,
    is_held: bool,
}

impl Sessions {
    pub(crate) fn put(&self, id: &str, session: &Session) {
        let value = serde_json::to_value(session).unwrap();
        self.0.items.lock().unwrap().insert(id.to_owned(), value);
    }

    pub(crate) fn get(&self, id: &str) -> Option<Session> {
        let value = self.0.items.lock().unwrap().get(id).cloned()?;
        Some(serde_json::from_value(value).unwrap())
    }

    /// A value in the state of a saved session.
    pub(crate) fn state(&self, id: &str, name: &str) -> Option<Value> {
        self.get(id)?.get(name).unwrap()
    }

    pub(crate) fn fail_load(&self, error: Error) {
        self.0.faults.lock().unwrap().load = Some(error);
    }

    pub(crate) fn fail_save(&self, error: Option<Error>) {
        self.0.faults.lock().unwrap().save = error;
    }

    /// Saves wait until somebody calls it with `false`.
    pub(crate) fn hold(&self, is_held: bool) {
        self.0.faults.lock().unwrap().is_held = is_held;
    }

    /// The ids and the sessions of all calls of a save, also of the ones that failed or wait.
    pub(crate) fn saved(&self) -> Vec<(String, Value)> {
        self.0.saved.lock().unwrap().clone()
    }

    pub(crate) fn loads(&self) -> Vec<String> {
        self.0.loads.lock().unwrap().clone()
    }

    /// Who asked for the store, one time for each turn.
    pub(crate) fn contexts(&self) -> Vec<RequestContext> {
        self.0.contexts.lock().unwrap().clone()
    }
}

impl SessionStores for Sessions {
    fn for_request(
        &self,
        _: Option<&RequestScope>,
        context: &RequestContext,
    ) -> Arc<dyn SessionStore> {
        self.0.contexts.lock().unwrap().push(context.clone());
        Arc::new(self.clone())
    }
}

/// The id, and in the service also the owners.
fn name(key: &SessionKey) -> String {
    let owners = key.owners().iter().map(|(name, id)| format!("{name}={id}"));
    let parts: Vec<String> = owners.chain([key.session_id().to_owned()]).collect();
    parts.join("|")
}

impl SessionStore for Sessions {
    fn load<'a>(&'a self, key: &'a SessionKey) -> BoxFuture<'a, Result<Option<Session>>> {
        Box::pin(async move {
            self.0.loads.lock().unwrap().push(name(key));
            match self.0.faults.lock().unwrap().load.clone() {
                Some(error) => Err(error),
                None => Ok(self.get(&name(key))),
            }
        })
    }

    fn save<'a>(&'a self, key: &'a SessionKey, session: &'a Session) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            let value = serde_json::to_value(session)?;
            self.0
                .saved
                .lock()
                .unwrap()
                .push((name(key), value.clone()));
            until(|| !self.0.faults.lock().unwrap().is_held).await;
            if let Some(error) = self.0.faults.lock().unwrap().save.clone() {
                return Err(error);
            }
            self.0.items.lock().unwrap().insert(name(key), value);
            Ok(())
        })
    }

    fn delete<'a>(&'a self, key: &'a SessionKey) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            self.0.items.lock().unwrap().remove(&name(key));
            Ok(())
        })
    }
}

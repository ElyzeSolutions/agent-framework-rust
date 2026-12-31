//! State stores that remember what happened, and that a test can break.

use std::sync::{Arc, Mutex};

use agent_framework_core::BoxFuture;
use agent_framework_core::types::JsonMap;
use agent_framework_foundry_hosting::{
    CallId, KeyPage, MemoryStateStores, StateItem, StateStore, StateStores, StoreError,
    StoreErrorKind, StoreResult, WriteRule,
};

type Fault = dyn Fn(&str, &JsonMap) -> Option<StoreErrorKind> + Send + Sync;

/// A clone is the same store.
#[derive(Clone, Default)]
pub(crate) struct States {
    inner: MemoryStateStores,
    seen: Arc<Mutex<Vec<String>>>,
    names: Arc<Mutex<Vec<String>>>,
    fault: Arc<Mutex<Option<Arc<Fault>>>>,
}

impl States {
    /// The operations, for example `get lineage-…`.
    pub(crate) fn seen(&self) -> Vec<String> {
        self.seen.lock().unwrap().clone()
    }

    /// A write fails when the function gives a kind of error for its key and its value.
    pub(crate) fn fail_put(
        &self,
        fault: impl Fn(&str, &JsonMap) -> Option<StoreErrorKind> + Send + Sync + 'static,
    ) {
        *self.fault.lock().unwrap() = Some(Arc::new(fault));
    }

    pub(crate) fn repair(&self) {
        *self.fault.lock().unwrap() = None;
    }

    /// The values whose key begins with this, of all stores.
    pub(crate) async fn find(&self, start: &str) -> Vec<JsonMap> {
        let mut names = self.names.lock().unwrap().clone();
        names.sort();
        names.dedup();
        let mut found = Vec::new();
        for name in names {
            let store = self.inner.open(&name, None).await.unwrap();
            let mut after = None;
            loop {
                let page = store.keys(after.as_deref(), None).await.unwrap();
                for key in page.keys.iter().filter(|key| key.starts_with(start)) {
                    found.push(store.get(key, None).await.unwrap().unwrap().value);
                }
                after = page.next;
                if after.is_none() {
                    break;
                }
            }
        }
        found
    }

    /// The records of the calls of workflows, by the id of the call.
    pub(crate) async fn status(&self, call: &str) -> Option<String> {
        let all = self.find("response-").await;
        let own = all
            .iter()
            .find(|record| record["binding"]["response_id"] == call)?;
        Some(own["status"].as_str().unwrap().to_owned())
    }
}

impl StateStores for States {
    fn open<'a>(
        &'a self,
        name: &'a str,
        call: Option<&'a CallId>,
    ) -> BoxFuture<'a, StoreResult<Arc<dyn StateStore>>> {
        Box::pin(async move {
            self.names.lock().unwrap().push(name.to_owned());
            let store = self.inner.open(name, call).await?;
            let states = self.clone();
            Ok(Arc::new(Store { states, store }) as Arc<dyn StateStore>)
        })
    }
}

struct Store {
    states: States,
    store: Arc<dyn StateStore>,
}

impl Store {
    fn see(&self, what: &str, key: &str) {
        let mut seen = self.states.seen.lock().unwrap();
        seen.push(format!("{what} {key}"));
    }
}

impl StateStore for Store {
    fn get<'a>(
        &'a self,
        key: &'a str,
        call: Option<&'a CallId>,
    ) -> BoxFuture<'a, StoreResult<Option<StateItem>>> {
        self.see("get", key);
        self.store.get(key, call)
    }

    fn put<'a>(
        &'a self,
        key: &'a str,
        value: JsonMap,
        rule: WriteRule<'a>,
        call: Option<&'a CallId>,
    ) -> BoxFuture<'a, StoreResult<String>> {
        self.see("put", key);
        let fault = self.states.fault.lock().unwrap().clone();
        if let Some(kind) = fault.and_then(|fault| fault(key, &value)) {
            let error = StoreError::new(kind, "the store has a secret");
            return Box::pin(std::future::ready(Err(error)));
        }
        self.store.put(key, value, rule, call)
    }

    fn delete<'a>(
        &'a self,
        key: &'a str,
        etag: Option<&'a str>,
        call: Option<&'a CallId>,
    ) -> BoxFuture<'a, StoreResult<bool>> {
        self.see("delete", key);
        self.store.delete(key, etag, call)
    }

    fn keys<'a>(
        &'a self,
        after: Option<&'a str>,
        call: Option<&'a CallId>,
    ) -> BoxFuture<'a, StoreResult<KeyPage>> {
        self.store.keys(after, call)
    }
}

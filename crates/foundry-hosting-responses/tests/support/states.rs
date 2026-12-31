//! State stores that remember what happened, and that a test can break.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::JsonMap;
use agent_framework_foundry_hosting::{
    CallId, KeyPage, MemoryStateStores, StateItem, StateStore, StateStores, StoreError,
    StoreErrorKind, StoreResult, WriteRule,
};

use serde_json::Value;

use super::signal::Signal;

type Fault = dyn Fn(&str, &Value) -> Option<StoreErrorKind> + Send + Sync;
type Rule = dyn Fn(&str, &Value) -> bool + Send + Sync;

/// The first write that a test holds.
#[derive(Clone)]
pub(crate) struct Hold {
    rule: Arc<Rule>,
    /// The write is there.
    pub(crate) reached: Signal,
    /// The write can go on.
    pub(crate) release: Signal,
}

/// A clone is the same store.
#[derive(Clone, Default)]
pub(crate) struct States {
    inner: MemoryStateStores,
    seen: Arc<Mutex<Vec<String>>>,
    names: Arc<Mutex<Vec<String>>>,
    fault: Arc<Mutex<Option<Arc<Fault>>>>,
    lost: Arc<Mutex<Option<Arc<Fault>>>>,
    hold: Arc<Mutex<Option<Hold>>>,
}

impl States {
    /// The operations, for example `get lineage-…`.
    pub(crate) fn seen(&self) -> Vec<String> {
        self.seen.lock().unwrap().clone()
    }

    /// A write fails when the function gives a kind of error for its key and its value.
    pub(crate) fn fail_put(
        &self,
        fault: impl Fn(&str, &Value) -> Option<StoreErrorKind> + Send + Sync + 'static,
    ) {
        *self.fault.lock().unwrap() = Some(Arc::new(fault));
    }

    /// The same, but the value is saved before the write fails.
    pub(crate) fn fail_after_put(
        &self,
        fault: impl Fn(&str, &Value) -> Option<StoreErrorKind> + Send + Sync + 'static,
    ) {
        *self.lost.lock().unwrap() = Some(Arc::new(fault));
    }

    /// The first write that fits waits for the test.
    pub(crate) fn hold_put(
        &self,
        rule: impl Fn(&str, &Value) -> bool + Send + Sync + 'static,
    ) -> Hold {
        let hold = Hold {
            rule: Arc::new(rule),
            reached: Signal::default(),
            release: Signal::default(),
        };
        *self.hold.lock().unwrap() = Some(hold.clone());
        hold
    }

    pub(crate) fn repair(&self) {
        *self.fault.lock().unwrap() = None;
        *self.lost.lock().unwrap() = None;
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

    /// The saved turn of an answer.
    pub(crate) async fn record(&self, id: &str) -> Option<JsonMap> {
        let all = self.find("response-").await;
        let mut all = all.into_iter();
        all.find(|record| record["binding"]["response_id"] == id)
    }

    /// How the saved turn of an answer ended.
    pub(crate) async fn status(&self, id: &str) -> Option<String> {
        let own = self.record(id).await?;
        Some(own["status"].as_str().unwrap().to_owned())
    }

    /// Waits until the saved turn of an answer ended so.
    pub(crate) async fn until_status(&self, id: &str, status: &str) {
        agent_framework_testkit::in_time(async {
            while self.status(id).await.as_deref() != Some(status) {
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        })
        .await;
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
        Box::pin(async move {
            let states = &self.states;
            let seen = Value::Object(value.clone());
            let mut hold = states.hold.lock().unwrap().clone();
            hold = hold.filter(|hold| (hold.rule)(key, &seen));
            if let Some(hold) = hold {
                *states.hold.lock().unwrap() = None;
                hold.reached.set();
                hold.release.wait().await;
            }
            let broken = |fault: &Mutex<Option<Arc<Fault>>>| {
                let fault = fault.lock().unwrap().clone();
                let kind = fault.and_then(|fault| fault(key, &seen));
                kind.map(|kind| StoreError::new(kind, "the store has a secret"))
            };
            if let Some(error) = broken(&states.fault) {
                return Err(error);
            }
            let after = broken(&states.lost);
            let etag = self.store.put(key, value, rule, call).await?;
            after.map_or(Ok(etag), Err)
        })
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

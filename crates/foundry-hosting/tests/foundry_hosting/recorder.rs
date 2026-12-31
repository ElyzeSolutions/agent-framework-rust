//! Writes down what a program does with the state stores.

use std::sync::{Arc, Mutex};

use agent_framework_core::BoxFuture;
use agent_framework_core::types::JsonMap;
use agent_framework_foundry_hosting::{
    CallId, KeyPage, MemoryStateStores, StateItem, StateStore, StateStores, StoreResult, WriteRule,
};

/// State stores with a list of all requests to them.
#[derive(Clone, Default)]
pub(crate) struct Recorder {
    inner: MemoryStateStores,
    log: Arc<Mutex<Vec<String>>>,
}

impl Recorder {
    pub(crate) fn log(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }

    fn write(&self, line: &str, call: Option<&CallId>) {
        let call = call.map_or("none", CallId::as_str);
        self.log.lock().unwrap().push(format!("{line} by {call}"));
    }
}

impl StateStores for Recorder {
    fn open<'a>(
        &'a self,
        name: &'a str,
        call: Option<&'a CallId>,
    ) -> BoxFuture<'a, StoreResult<Arc<dyn StateStore>>> {
        Box::pin(async move {
            self.write(&format!("open {name}"), call);
            let store = self.inner.open(name, call).await?;
            let all = self.clone();
            Ok(Arc::new(Recorded { store, all }) as Arc<dyn StateStore>)
        })
    }
}

struct Recorded {
    store: Arc<dyn StateStore>,
    all: Recorder,
}

impl StateStore for Recorded {
    fn get<'a>(
        &'a self,
        key: &'a str,
        call: Option<&'a CallId>,
    ) -> BoxFuture<'a, StoreResult<Option<StateItem>>> {
        self.all.write(&format!("get {key}"), call);
        self.store.get(key, call)
    }

    fn put<'a>(
        &'a self,
        key: &'a str,
        value: JsonMap,
        rule: WriteRule<'a>,
        call: Option<&'a CallId>,
    ) -> BoxFuture<'a, StoreResult<String>> {
        let kind = match rule {
            WriteRule::Always => "set",
            WriteRule::New => "create",
            WriteRule::Same(_) => "replace",
        };
        self.all.write(&format!("{kind} {key}"), call);
        self.store.put(key, value, rule, call)
    }

    fn delete<'a>(
        &'a self,
        key: &'a str,
        etag: Option<&'a str>,
        call: Option<&'a CallId>,
    ) -> BoxFuture<'a, StoreResult<bool>> {
        self.all.write(&format!("delete {key}"), call);
        self.store.delete(key, etag, call)
    }

    fn keys<'a>(
        &'a self,
        after: Option<&'a str>,
        call: Option<&'a CallId>,
    ) -> BoxFuture<'a, StoreResult<KeyPage>> {
        self.all.write("keys", call);
        self.store.keys(after, call)
    }
}

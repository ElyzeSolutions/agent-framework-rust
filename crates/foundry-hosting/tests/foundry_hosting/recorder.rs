//! Writes down what a program does with the state stores.

use std::sync::{Arc, Mutex};

use agent_framework_core::BoxFuture;
use agent_framework_core::types::JsonMap;
use agent_framework_foundry_hosting::{
    CallId, KeyPage, MemoryStateStores, StateItem, StateStore, StateStores, StoreResult, WriteRule,
};

/// Runs after each read and before each change. It gets the line for the log.
type Hook = Arc<dyn Fn(String) -> BoxFuture<'static, StoreResult<()>> + Send + Sync>;

/// State stores with a list of all requests to them.
#[derive(Clone, Default)]
pub(crate) struct Recorder {
    inner: MemoryStateStores,
    log: Arc<Mutex<Vec<String>>>,
    hook: Arc<Mutex<Option<Hook>>>,
}

impl Recorder {
    pub(crate) fn log(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }

    /// Runs this function at each request to a store. An error of it is the error of the request.
    pub(crate) fn hook<F>(&self, hook: impl Fn(String) -> F + Send + Sync + 'static)
    where
        F: Future<Output = StoreResult<()>> + Send + 'static,
    {
        let hook: Hook = Arc::new(move |line| Box::pin(hook(line)));
        *self.hook.lock().unwrap() = Some(hook);
    }

    pub(crate) fn unhook(&self) {
        *self.hook.lock().unwrap() = None;
    }

    async fn run_hook(&self, line: String) -> StoreResult<()> {
        let hook = self.hook.lock().unwrap().clone();
        match hook {
            Some(hook) => hook(line).await,
            None => Ok(()),
        }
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
        Box::pin(async move {
            let line = format!("get {key}");
            self.all.write(&line, call);
            let item = self.store.get(key, call).await?;
            self.all.run_hook(line).await?;
            Ok(item)
        })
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
            other => panic!("{other:?} is new"),
        };
        Box::pin(async move {
            let line = format!("{kind} {key}");
            self.all.write(&line, call);
            self.all.run_hook(line).await?;
            self.store.put(key, value, rule, call).await
        })
    }

    fn delete<'a>(
        &'a self,
        key: &'a str,
        etag: Option<&'a str>,
        call: Option<&'a CallId>,
    ) -> BoxFuture<'a, StoreResult<bool>> {
        Box::pin(async move {
            let line = format!("delete {key}");
            self.all.write(&line, call);
            self.all.run_hook(line).await?;
            self.store.delete(key, etag, call).await
        })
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

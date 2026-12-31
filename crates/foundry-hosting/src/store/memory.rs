//! State stores in memory.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use agent_framework_core::BoxFuture;
use agent_framework_core::types::JsonMap;

use super::{
    KeyPage, StateItem, StateStore, StateStores, StoreResult, WriteRule, check_delete, check_key,
    check_rule,
};
use crate::CallId;

type Items = BTreeMap<String, StateItem>;

/// State stores that are gone when the process ends, for tests. Nothing limits their size. A clone has the same values.
#[derive(Clone, Default)]
pub struct MemoryStateStores(Arc<Mutex<HashMap<String, Items>>>);

impl fmt::Debug for MemoryStateStores {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("MemoryStateStores")
    }
}

impl MemoryStateStores {
    /// Without a store.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<String, Items>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl StateStores for MemoryStateStores {
    fn open<'a>(
        &'a self,
        name: &'a str,
        _: Option<&'a CallId>,
    ) -> BoxFuture<'a, StoreResult<Arc<dyn StateStore>>> {
        let (all, name) = (self.clone(), name.to_owned());
        Box::pin(async move { Ok(Arc::new(Store { all, name }) as Arc<dyn StateStore>) })
    }
}

struct Store {
    all: MemoryStateStores,
    name: String,
}

impl Store {
    fn with<T>(&self, work: impl FnOnce(&mut Items) -> T) -> T {
        work(self.all.lock().entry(self.name.clone()).or_default())
    }
}

impl StateStore for Store {
    fn get<'a>(
        &'a self,
        key: &'a str,
        _: Option<&'a CallId>,
    ) -> BoxFuture<'a, StoreResult<Option<StateItem>>> {
        Box::pin(async move {
            check_key(key)?;
            Ok(self.with(|items| items.get(key).cloned()))
        })
    }

    fn put<'a>(
        &'a self,
        key: &'a str,
        value: JsonMap,
        rule: WriteRule<'a>,
        _: Option<&'a CallId>,
    ) -> BoxFuture<'a, StoreResult<String>> {
        Box::pin(async move {
            check_key(key)?;
            self.with(|items| {
                check_rule(items.get(key).map(|item| &*item.etag), rule)?;
                let etag = uuid::Uuid::new_v4().simple().to_string();
                let item = StateItem {
                    value,
                    etag: etag.clone(),
                };
                items.insert(key.to_owned(), item);
                Ok(etag)
            })
        })
    }

    fn delete<'a>(
        &'a self,
        key: &'a str,
        etag: Option<&'a str>,
        _: Option<&'a CallId>,
    ) -> BoxFuture<'a, StoreResult<bool>> {
        Box::pin(async move {
            check_key(key)?;
            self.with(|items| {
                check_delete(items.get(key).map(|item| &*item.etag), etag)?;
                Ok(items.remove(key).is_some())
            })
        })
    }

    fn keys<'a>(
        &'a self,
        _: Option<&'a str>,
        _: Option<&'a CallId>,
    ) -> BoxFuture<'a, StoreResult<KeyPage>> {
        Box::pin(async move {
            let keys = self.with(|items| items.keys().cloned().collect());
            Ok(KeyPage { keys, next: None })
        })
    }
}

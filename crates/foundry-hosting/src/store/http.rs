//! The state store of a Foundry project.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::JsonMap;
use agent_framework_hosting::{Shelf, ShelfLimits};
use agent_framework_transport::{Transport, encoded};
use http::Method;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::OnceCell;

use super::storage::no_form;
use super::{
    KeyPage, ProjectStorage, StateItem, StateStore, StateStores, StorageRequest, StoreErrorKind,
    StoreResult, WriteRule, check_key,
};
use crate::CallId;
use crate::hash::segment;

/// The service forgets a value that nobody wrote for this time: 30 days.
pub(super) const LIFE: Duration = Duration::from_hours(30 * 24);

/// The state stores of a Foundry project. A clone is the same connection.
///
/// It asks one time for each name whether the store is there, and remembers the 256 names that were used last.
#[derive(Clone)]
pub struct HttpStateStores(Arc<Inner>);

struct Inner {
    storage: ProjectStorage,
    known: Shelf<String, Arc<OnceCell<()>>>,
}

impl fmt::Debug for HttpStateStores {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("HttpStateStores")
    }
}

impl HttpStateStores {
    /// Uses this connection. Its address is the one of the project, and it adds the login for the scope `https://ai.azure.com/.default`.
    #[must_use]
    pub fn new(transport: Arc<dyn Transport>) -> Self {
        Self::over(ProjectStorage::new(transport))
    }

    /// Uses the connection that another part of the host has too.
    #[must_use]
    pub fn over(storage: ProjectStorage) -> Self {
        let limits = ShelfLimits {
            entries: 256,
            idle: None,
        };
        let known = Shelf::new(limits);
        Self(Arc::new(Inner { storage, known }))
    }

    /// Connects to the project of these settings.
    ///
    /// # Errors
    ///
    /// The address of the project is missing or wrong.
    #[cfg(feature = "reqwest")]
    pub fn connect(
        config: &crate::HostConfig,
        credential: Arc<dyn agent_framework_transport::TokenCredential>,
    ) -> agent_framework_core::types::Result<Self> {
        ProjectStorage::connect(config, credential).map(Self::over)
    }
}

impl StateStores for HttpStateStores {
    fn open<'a>(
        &'a self,
        name: &'a str,
        call: Option<&'a CallId>,
    ) -> BoxFuture<'a, StoreResult<Arc<dyn StateStore>>> {
        Box::pin(async move {
            let known = self.0.known.get(&name.to_owned());
            let known = known.unwrap_or_else(|| {
                let new = Arc::default();
                self.0.known.put(name.to_owned(), Arc::clone(&new));
                new
            });
            // Requests at the same time wait for one answer. A failed one is not kept, so the next request asks again.
            known
                .get_or_try_init(|| self.0.find_or_make(name, call))
                .await?;
            Ok(Arc::new(Store {
                inner: Arc::clone(&self.0),
                name: name.to_owned(),
            }) as Arc<dyn StateStore>)
        })
    }
}

impl Inner {
    async fn find_or_make(&self, name: &str, call: Option<&CallId>) -> StoreResult<()> {
        let path = format!("state_stores/{}", segment(name));
        match self.read(&path, call).await {
            Err(error) if error.kind() == StoreErrorKind::NotFound => {}
            found => return found.map(drop),
        }
        let body = json!({
            "name": name,
            "user_isolation": true,
            "item_ttl_seconds": LIFE.as_secs(),
        });
        let ask = StorageRequest::new("state_stores", call).with_body(body);
        match self.storage.send(Method::POST, &ask).await {
            // Another container made it in the same moment.
            Err(error) if error.kind() == StoreErrorKind::Exists => {
                self.read(&path, call).await.map(drop)
            }
            made => made.map(drop),
        }
    }

    async fn read(&self, path: &str, call: Option<&CallId>) -> StoreResult<Value> {
        let ask = StorageRequest::new(path, call);
        self.storage.send(Method::GET, &ask).await
    }
}

struct Store {
    inner: Arc<Inner>,
    name: String,
}

#[derive(Deserialize)]
struct Item {
    #[serde(default)]
    value: JsonMap,
    #[serde(default)]
    etag: Option<String>,
}

#[derive(Deserialize)]
struct Page {
    #[serde(default)]
    data: Vec<Key>,
    #[serde(default)]
    last_id: Option<String>,
    #[serde(default)]
    has_more: bool,
}

#[derive(Deserialize)]
struct Key {
    key: String,
}

fn read<T: for<'de> Deserialize<'de>>(value: Value) -> StoreResult<T> {
    serde_json::from_value(value).map_err(|_| no_form())
}

impl Store {
    fn path(&self) -> String {
        format!("state_stores/{}", segment(&self.name))
    }

    fn item(&self, key: &str) -> StoreResult<String> {
        check_key(key)?;
        Ok(format!("{}/items/{}", self.path(), segment(key)))
    }

    /// The store itself can be gone. Then the next request must make it again.
    fn forget_missing<T>(&self, result: StoreResult<T>) -> StoreResult<T> {
        if let Err(error) = &result
            && error.kind() == StoreErrorKind::NotFound
        {
            self.inner.known.remove(&self.name);
        }
        result
    }
}

impl StateStore for Store {
    fn get<'a>(
        &'a self,
        key: &'a str,
        call: Option<&'a CallId>,
    ) -> BoxFuture<'a, StoreResult<Option<StateItem>>> {
        Box::pin(async move {
            let path = self.item(key)?;
            let found = self.inner.read(&path, call).await;
            let item: Item = match found {
                Ok(found) => read(found)?,
                Err(error) if error.kind() == StoreErrorKind::NotFound => return Ok(None),
                Err(error) => return Err(error),
            };
            Ok(Some(StateItem {
                value: item.value,
                etag: item.etag.unwrap_or_default(),
            }))
        })
    }

    fn put<'a>(
        &'a self,
        key: &'a str,
        value: JsonMap,
        rule: WriteRule<'a>,
        call: Option<&'a CallId>,
    ) -> BoxFuture<'a, StoreResult<String>> {
        Box::pin(async move {
            let (method, path, body) = match rule {
                WriteRule::New => {
                    check_key(key)?;
                    let body = json!({"key": key, "value": value});
                    (Method::POST, format!("{}/items", self.path()), body)
                }
                _ => (Method::PUT, self.item(key)?, json!({"value": value})),
            };
            let ask = StorageRequest {
                if_match: match rule {
                    WriteRule::Same(etag) => Some(etag),
                    WriteRule::Always | WriteRule::New => None,
                },
                ..StorageRequest::new(path, call).with_body(body)
            };
            let written = self.inner.storage.send(method, &ask).await;
            let item: Item = read(self.forget_missing(written)?)?;
            Ok(item.etag.unwrap_or_default())
        })
    }

    fn delete<'a>(
        &'a self,
        key: &'a str,
        etag: Option<&'a str>,
        call: Option<&'a CallId>,
    ) -> BoxFuture<'a, StoreResult<bool>> {
        Box::pin(async move {
            let ask = StorageRequest {
                if_match: etag,
                ..StorageRequest::new(self.item(key)?, call)
            };
            let deleted = self.inner.storage.send(Method::DELETE, &ask).await;
            match deleted {
                // Without an id there was nothing to delete.
                Ok(deleted) => Ok(deleted.get("id").is_some_and(|id| !id.is_null())),
                Err(error) if error.kind() == StoreErrorKind::NotFound => Ok(false),
                Err(error) => Err(error),
            }
        })
    }

    fn keys<'a>(
        &'a self,
        after: Option<&'a str>,
        call: Option<&'a CallId>,
    ) -> BoxFuture<'a, StoreResult<KeyPage>> {
        Box::pin(async move {
            let after = after.map(|after| format!("&after={}", encoded(after)));
            let ask = StorageRequest {
                query: format!("{}&order=desc", after.unwrap_or_default()),
                ..StorageRequest::new(format!("{}/items:keys", self.path()), call)
            };
            let found = self.inner.storage.send(Method::GET, &ask).await;
            let page: Page = read(self.forget_missing(found)?)?;
            Ok(KeyPage {
                keys: page.data.into_iter().map(|key| key.key).collect(),
                next: page.last_id.filter(|_| page.has_more),
            })
        })
    }
}

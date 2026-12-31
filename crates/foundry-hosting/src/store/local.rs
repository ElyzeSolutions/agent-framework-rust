//! State stores in files, for your own machine. The files are the ones of the Python packages.

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::UNIX_EPOCH;

use agent_framework_agent::files::{SystemMove, exclusively, replace_file};
use agent_framework_core::types::{JsonMap, Result};
use agent_framework_core::{BoxFuture, Clock, SystemClock};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::http::LIFE;
use super::{
    KeyPage, StateItem, StateStore, StateStores, StoreError, StoreErrorKind, StoreResult,
    WriteRule, check_delete, check_key, check_rule,
};
use crate::hash::{segment, short_sha256};
use crate::{CallId, HostConfig};

/// How many keys one page has.
const PAGE: usize = 20;

/// State stores in a folder, one file for each. Two programs must not write into one folder at the same time.
///
/// It is for work on your own machine. There is no user, so everybody who can read the folder can read all state.
#[derive(Clone)]
pub struct LocalStateStores {
    folder: Arc<Path>,
    clock: Arc<dyn Clock>,
}

impl fmt::Debug for LocalStateStores {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut debug = f.debug_struct("LocalStateStores");
        debug.field("folder", &self.folder).finish_non_exhaustive()
    }
}

impl LocalStateStores {
    /// Uses this folder. The first store makes it.
    pub fn new(folder: impl Into<PathBuf>) -> Self {
        Self {
            folder: folder.into().into(),
            clock: Arc::new(SystemClock),
        }
    }

    /// Uses the folder `state_stores` in the folder of these settings.
    #[must_use]
    pub fn of(config: &HostConfig) -> Self {
        Self::new(config.state_root.join("state_stores"))
    }

    /// Uses another clock.
    #[must_use]
    pub fn with_clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.clock = clock;
        self
    }
}

impl StateStores for LocalStateStores {
    fn open<'a>(
        &'a self,
        name: &'a str,
        _: Option<&'a CallId>,
    ) -> BoxFuture<'a, StoreResult<Arc<dyn StateStore>>> {
        Box::pin(async move {
            let store = Store {
                path: self.folder.join(format!("{}.json", segment(name))),
                name: name.into(),
                clock: Arc::clone(&self.clock),
            };
            store.make().await?;
            Ok(Arc::new(store) as Arc<dyn StateStore>)
        })
    }
}

struct Store {
    path: PathBuf,
    name: Arc<str>,
    clock: Arc<dyn Clock>,
}

/// The whole file.
#[derive(Serialize, Deserialize)]
struct Document {
    store: Head,
    items: BTreeMap<String, Item>,
}

#[derive(Serialize, Deserialize)]
struct Head {
    id: String,
    object: String,
    name: String,
    user_isolation: bool,
    /// Seconds, or -1 for a value that stays.
    item_ttl_seconds: i64,
    description: Option<String>,
    tags: Option<BTreeMap<String, String>>,
    created_at: i64,
    updated_at: i64,
}

#[derive(Serialize, Deserialize)]
struct Item {
    id: String,
    object: String,
    key: String,
    value: JsonMap,
    tags: Option<Value>,
    etag: String,
    created_at: i64,
    updated_at: i64,
    expires_at: Option<i64>,
}

impl Store {
    fn now(&self) -> i64 {
        let since = self.clock.wall().duration_since(UNIX_EPOCH);
        i64::try_from(since.unwrap_or_default().as_secs()).unwrap_or(i64::MAX)
    }

    async fn make(&self) -> StoreResult<()> {
        let (name, now) = (Arc::clone(&self.name), self.now());
        self.exclusively(move |path| {
            if read(path)?.is_some() {
                return Ok(());
            }
            let store = Head {
                id: format!("ss_{}", short_sha256(name.as_bytes())),
                object: "state_store".to_owned(),
                name: name.to_string(),
                user_isolation: true,
                item_ttl_seconds: i64::try_from(LIFE.as_secs()).unwrap_or(-1),
                description: None,
                tags: Some(BTreeMap::new()),
                created_at: now,
                updated_at: now,
            };
            let items = BTreeMap::new();
            write(path, &Document { store, items })
        })
        .await
    }

    async fn exclusively<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Path) -> StoreResult<T> + Send + 'static,
    ) -> StoreResult<T> {
        let done: Result<StoreResult<T>> =
            exclusively(self.path.clone(), move |path| Ok(work(path))).await;
        done.unwrap_or_else(|_| Err(failed("The work on a state file did not end.")))
    }

    /// Reads the file and drops what is too old.
    async fn with<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Path, &mut Document) -> StoreResult<T> + Send + 'static,
    ) -> StoreResult<T> {
        let now = self.now();
        self.exclusively(move |path| {
            let Some(mut document) = read(path)? else {
                let text = "The state store does not exist.";
                return Err(StoreError::new(StoreErrorKind::NotFound, text));
            };
            let is_fresh = |item: &Item| item.expires_at.is_none_or(|end| end > now);
            document.items.retain(|_, item| is_fresh(item));
            work(path, &mut document)
        })
        .await
    }
}

fn failed(text: impl Into<String>) -> StoreError {
    StoreError::new(StoreErrorKind::Unavailable, text)
}

fn read(path: &Path) -> StoreResult<Option<Document>> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(failed(format!("A state file cannot be read: {error}"))),
    };
    let document = serde_json::from_slice(&bytes);
    // The text of the error can have a part of a value.
    let document = document.map_err(|_| failed("A state file has not the expected form."))?;
    Ok(Some(document))
}

fn write(path: &Path, document: &Document) -> StoreResult<()> {
    let bytes = serde_json::to_vec_pretty(document);
    let bytes = bytes.map_err(|_| failed("A state has no JSON form."))?;
    let folder = path.parent().unwrap_or(path);
    let written = fs::create_dir_all(folder).and_then(|()| replace_file(path, &bytes, &SystemMove));
    written.map_err(|error| failed(format!("A state file cannot be written: {error}")))
}

impl StateStore for Store {
    fn get<'a>(
        &'a self,
        key: &'a str,
        _: Option<&'a CallId>,
    ) -> BoxFuture<'a, StoreResult<Option<StateItem>>> {
        let key = key.to_owned();
        Box::pin(async move {
            check_key(&key)?;
            self.with(move |_, document| {
                let item = document.items.remove(&key);
                Ok(item.map(|item| StateItem {
                    value: item.value,
                    etag: item.etag,
                }))
            })
            .await
        })
    }

    fn put<'a>(
        &'a self,
        key: &'a str,
        value: JsonMap,
        rule: WriteRule<'a>,
        _: Option<&'a CallId>,
    ) -> BoxFuture<'a, StoreResult<String>> {
        let (key, now, name) = (key.to_owned(), self.now(), Arc::clone(&self.name));
        let mark = match rule {
            WriteRule::Same(etag) => Some(etag.to_owned()),
            WriteRule::Always | WriteRule::New => None,
        };
        let is_new = rule == WriteRule::New;
        Box::pin(async move {
            check_key(&key)?;
            self.with(move |path, document| {
                let rule = match &mark {
                    Some(etag) => WriteRule::Same(etag),
                    None if is_new => WriteRule::New,
                    None => WriteRule::Always,
                };
                let current = document.items.get(&key);
                check_rule(current.map(|item| &*item.etag), rule)?;
                let life = Some(document.store.item_ttl_seconds).filter(|life| *life != -1);
                let etag = format!("\"local-{}\"", uuid::Uuid::new_v4().simple());
                let item = Item {
                    id: format!("it_{}", short_sha256(format!("{name}/{key}").as_bytes())),
                    object: "state_store.item".to_owned(),
                    key: key.clone(),
                    value,
                    tags: None,
                    etag: etag.clone(),
                    created_at: current.map_or(now, |item| item.created_at),
                    updated_at: now,
                    expires_at: life.map(|life| now.saturating_add(life)),
                };
                document.items.insert(key, item);
                write(path, document)?;
                Ok(etag)
            })
            .await
        })
    }

    fn delete<'a>(
        &'a self,
        key: &'a str,
        etag: Option<&'a str>,
        _: Option<&'a CallId>,
    ) -> BoxFuture<'a, StoreResult<bool>> {
        let (key, etag) = (key.to_owned(), etag.map(str::to_owned));
        Box::pin(async move {
            check_key(&key)?;
            self.with(move |path, document| {
                let current = document.items.get(&key);
                check_delete(current.map(|item| &*item.etag), etag.as_deref())?;
                if document.items.remove(&key).is_none() {
                    return Ok(false);
                }
                write(path, document)?;
                Ok(true)
            })
            .await
        })
    }

    fn keys<'a>(
        &'a self,
        after: Option<&'a str>,
        _: Option<&'a CallId>,
    ) -> BoxFuture<'a, StoreResult<KeyPage>> {
        let after = after.map(str::to_owned);
        Box::pin(async move {
            self.with(move |_, document| {
                let mut items: Vec<&Item> = document.items.values().collect();
                items.sort_by_key(|item| std::cmp::Reverse((item.created_at, &item.id)));
                let start = match &after {
                    None => 0,
                    Some(after) => {
                        let place = items.iter().position(|item| item.id == *after);
                        // The item can be deleted. Python gives an empty page then, too.
                        place.map_or(items.len(), |place| place + 1)
                    }
                };
                let rest = items.get(start..).unwrap_or_default();
                let page = rest.get(..PAGE).unwrap_or(rest);
                let last = page.last().map(|item| item.id.clone());
                Ok(KeyPage {
                    keys: page.iter().map(|item| item.key.clone()).collect(),
                    next: last.filter(|_| rest.len() > page.len()),
                })
            })
            .await
        })
    }
}

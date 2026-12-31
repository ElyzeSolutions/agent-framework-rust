//! The store in memory, with a list of what it was asked.

use std::sync::{Arc, Mutex, MutexGuard};

use agent_framework_core::BoxFuture;
use agent_framework_types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_vectors::store::{
    Capabilities, ListRequest, RawCollection, RawSearch, StoredRecord, VectorStore,
};
use agent_framework_vectors::{Definition, InMemoryStore, Key, SearchResults};
use tokio::task::yield_now;

#[derive(Default)]
pub struct Seen {
    pub ensured: usize,
    pub upserts: Vec<Vec<StoredRecord>>,
    pub searches: Vec<RawSearch>,
    /// Each write and each search fails with this kind of error.
    pub fail: Option<ErrorKind>,
}

impl Seen {
    fn check(&self) -> Result<()> {
        self.fail
            .map_or(Ok(()), |kind| Err(Error::new(kind, "The store failed.")))
    }
}

#[derive(Clone, Default)]
pub struct Watched {
    store: InMemoryStore,
    seen: Arc<Mutex<Seen>>,
}

impl Watched {
    pub fn seen(&self) -> MutexGuard<'_, Seen> {
        self.seen.lock().unwrap()
    }

    pub fn fail(&self, kind: ErrorKind) {
        self.seen().fail = Some(kind);
    }

    /// The values of all written records.
    pub fn written(&self) -> Vec<JsonMap> {
        let seen = self.seen();
        let records = seen.upserts.iter().flatten();
        records.map(|record| record.values.clone()).collect()
    }

    /// The text of each search.
    pub fn questions(&self) -> Vec<String> {
        let seen = self.seen();
        let texts = seen.searches.iter().filter_map(RawSearch::text);
        texts.map(str::to_owned).collect()
    }
}

struct WatchedCollection {
    next: Arc<dyn RawCollection>,
    seen: Arc<Mutex<Seen>>,
}

impl VectorStore for Watched {
    fn collection(
        &self,
        name: &str,
        definition: Arc<Definition>,
    ) -> Result<Arc<dyn RawCollection>> {
        Ok(Arc::new(WatchedCollection {
            next: self.store.collection(name, definition)?,
            seen: Arc::clone(&self.seen),
        }))
    }

    fn list_collections<'a>(&'a self, options: &'a JsonMap) -> BoxFuture<'a, Result<Vec<String>>> {
        self.store.list_collections(options)
    }

    fn delete_collection<'a>(
        &'a self,
        name: &'a str,
        options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<()>> {
        self.store.delete_collection(name, options)
    }
}

impl RawCollection for WatchedCollection {
    fn name(&self) -> &str {
        self.next.name()
    }

    fn definition(&self) -> &Arc<Definition> {
        self.next.definition()
    }

    fn capabilities(&self) -> &Capabilities {
        self.next.capabilities()
    }

    fn exists<'a>(&'a self, options: &'a JsonMap) -> BoxFuture<'a, Result<bool>> {
        self.next.exists(options)
    }

    fn ensure_exists<'a>(&'a self, options: &'a JsonMap) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            self.seen.lock().unwrap().ensured += 1;
            // Another run gets its turn here, so it could do something before the collection is there.
            for _ in 0..5 {
                yield_now().await;
            }
            self.next.ensure_exists(options).await
        })
    }

    fn ensure_deleted<'a>(&'a self, options: &'a JsonMap) -> BoxFuture<'a, Result<()>> {
        self.next.ensure_deleted(options)
    }

    fn upsert<'a>(
        &'a self,
        records: Vec<StoredRecord>,
        options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<Vec<Key>>> {
        Box::pin(async move {
            {
                let mut seen = self.seen.lock().unwrap();
                seen.check()?;
                seen.upserts.push(records.clone());
            }
            self.next.upsert(records, options).await
        })
    }

    fn get<'a>(
        &'a self,
        keys: &'a [Key],
        include_vectors: bool,
        options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<Vec<StoredRecord>>> {
        self.next.get(keys, include_vectors, options)
    }

    fn list<'a>(
        &'a self,
        request: ListRequest,
        options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<Vec<StoredRecord>>> {
        self.next.list(request, options)
    }

    fn delete<'a>(&'a self, keys: &'a [Key], options: &'a JsonMap) -> BoxFuture<'a, Result<()>> {
        self.next.delete(keys, options)
    }

    fn search<'a>(
        &'a self,
        request: RawSearch,
        options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<SearchResults<StoredRecord>>> {
        Box::pin(async move {
            {
                let mut seen = self.seen.lock().unwrap();
                seen.searches.push(request.clone());
                seen.check()?;
            }
            self.next.search(request, options).await
        })
    }
}

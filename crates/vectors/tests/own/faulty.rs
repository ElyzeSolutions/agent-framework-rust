//! The store in memory with one mistake.

use std::future::pending;
use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_testkit::{WriteTrouble, WriteTroubles};
use agent_framework_types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_vectors::store::{
    Capabilities, ListRequest, RawCollection, RawSearch, StoredRecord, VectorStore,
};
use agent_framework_vectors::{Definition, InMemoryStore, Key, SearchResult, SearchResults};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    /// It forgets the filter.
    NoFilter,
    /// It takes the best records first and filters them then.
    FilterAfterTop,
    /// It forgets the limit of the score.
    NoThreshold,
    /// It gives the keys of a write in another order.
    KeysReversed,
    /// It forgets how many records to jump over.
    NoSkip,
    /// It forgets the order of a list.
    NoOrder,
    /// It cannot order a list, and it says so. The contract allows that.
    OrderRefused,
    /// It does not say that it does not know an option.
    OptionsIgnored,
    /// It loses the records after the first 1000.
    OneRequest,
    /// Its score is not the one of the metric.
    OtherScore,
    /// It loses a backslash, as a query text with a bad escape does.
    BadEscape,
    /// It deletes nothing.
    NoDelete,
    /// It deletes the collection, but says that it is there.
    AlwaysThere,
    /// It writes the records of one request one by one, and each of these writes can have a trouble.
    InParts,
}

pub struct FaultyStore {
    pub store: InMemoryStore,
    pub fault: Fault,
    pub troubles: WriteTroubles,
}

impl FaultyStore {
    pub fn new(store: InMemoryStore, fault: Fault) -> Self {
        let troubles = WriteTroubles::default();
        Self {
            store,
            fault,
            troubles,
        }
    }
}

struct Faulty {
    next: Arc<dyn RawCollection>,
    fault: Fault,
    troubles: WriteTroubles,
}

impl Faulty {
    fn has(&self, fault: Fault) -> bool {
        self.fault == fault
    }

    async fn write_in_parts(
        &self,
        records: Vec<StoredRecord>,
        options: &JsonMap,
    ) -> Result<Vec<Key>> {
        let mut keys = Vec::new();
        for record in records {
            let trouble = self.troubles.next();
            if trouble != Some(WriteTrouble::NotWritten) {
                keys.extend(self.next.upsert(vec![record], options).await?);
            }
            match trouble {
                None => {}
                Some(WriteTrouble::Silence) => pending().await,
                Some(_) => return Err(Error::new(ErrorKind::Storage, "the store is gone")),
            }
        }
        Ok(keys)
    }

    async fn filter_after_top(
        &self,
        mut request: RawSearch,
        options: &JsonMap,
    ) -> Result<SearchResults<StoredRecord>> {
        let mut all = request.clone();
        (all.top, all.skip) = (usize::MAX, 0);
        let fitting = self.next.search(all, options).await?.collect().await?;
        request.filter = None;
        let best = self.next.search(request, options).await?.collect().await?;
        let is_fitting = |found: &SearchResult<StoredRecord>| {
            let mut fitting = fitting.iter();
            fitting.any(|other| other.record.values == found.record.values)
        };
        let kept = best.into_iter().filter(is_fitting).collect();
        Ok(SearchResults::new(kept))
    }
}

impl VectorStore for FaultyStore {
    fn collection(
        &self,
        name: &str,
        definition: Arc<Definition>,
    ) -> Result<Arc<dyn RawCollection>> {
        Ok(Arc::new(Faulty {
            next: self.store.collection(name, definition)?,
            fault: self.fault,
            troubles: self.troubles.clone(),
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

impl RawCollection for Faulty {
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
        Box::pin(
            async move { Ok(self.has(Fault::AlwaysThere) || self.next.exists(options).await?) },
        )
    }

    fn ensure_exists<'a>(&'a self, options: &'a JsonMap) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            if self.has(Fault::OptionsIgnored) {
                return self.next.ensure_exists(&JsonMap::new()).await;
            }
            self.next.ensure_exists(options).await
        })
    }

    fn ensure_deleted<'a>(&'a self, options: &'a JsonMap) -> BoxFuture<'a, Result<()>> {
        self.next.ensure_deleted(options)
    }

    fn upsert<'a>(
        &'a self,
        mut records: Vec<StoredRecord>,
        options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<Vec<Key>>> {
        Box::pin(async move {
            if self.has(Fault::InParts) {
                return self.write_in_parts(records, options).await;
            }
            let mut keys = Vec::new();
            if self.has(Fault::OneRequest) {
                let lost = records.split_off(records.len().min(1000));
                for record in &lost {
                    keys.extend(record.key(self.next.definition())?);
                }
            }
            if self.has(Fault::BadEscape) {
                for value in records.iter_mut().flat_map(|one| one.values.values_mut()) {
                    if let Value::String(text) = value {
                        *text = text.replace('\\', "");
                    }
                }
            }
            let mut written = self.next.upsert(records, options).await?;
            if self.has(Fault::KeysReversed) {
                written.reverse();
            }
            written.append(&mut keys);
            Ok(written)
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
        mut request: ListRequest,
        options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<Vec<StoredRecord>>> {
        match self.fault {
            Fault::OrderRefused if !request.order_by.is_empty() => {
                let refused = Error::new(ErrorKind::Unsupported, "no order");
                return Box::pin(std::future::ready(Err(refused)));
            }
            Fault::NoFilter => request.filter = None,
            Fault::NoSkip => request.skip = 0,
            Fault::NoOrder => request.order_by.clear(),
            _ => {}
        }
        self.next.list(request, options)
    }

    fn delete<'a>(&'a self, keys: &'a [Key], options: &'a JsonMap) -> BoxFuture<'a, Result<()>> {
        if self.has(Fault::NoDelete) {
            return Box::pin(std::future::ready(Ok(())));
        }
        self.next.delete(keys, options)
    }

    fn search<'a>(
        &'a self,
        mut request: RawSearch,
        options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<SearchResults<StoredRecord>>> {
        Box::pin(async move {
            match self.fault {
                Fault::NoFilter => request.filter = None,
                Fault::NoThreshold => request.score_threshold = None,
                Fault::FilterAfterTop => return self.filter_after_top(request, options).await,
                _ => {}
            }
            let results = self.next.search(request, options).await?;
            if !self.has(Fault::OtherScore) {
                return Ok(results);
            }
            let results = results.collect().await?.into_iter();
            let changed = results
                .map(|found| SearchResult::new(found.record, found.score.map(|it| it + 1.0)));
            Ok(SearchResults::new(changed.collect()))
        })
    }
}

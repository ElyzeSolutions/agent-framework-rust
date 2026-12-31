//! A store that takes only some texts as keys, for example UUIDs. The checks write short names, and this layer changes them.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use agent_framework_core::BoxFuture;
use agent_framework_types::{JsonMap, Result};
use serde_json::Value;

use crate::definition::{Definition, FieldType};
use crate::filter::{Condition, Test};
use crate::key::Key;
use crate::store::{
    Capabilities, ListRequest, RawCollection, RawSearch, SearchResult, SearchResults, StoredRecord,
    VectorStore,
};

pub(super) type KeyOf = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;

/// Changes the keys on their way to the store and back.
#[derive(Clone)]
struct Names {
    change: KeyOf,
    /// The name of each key that the store got.
    known: Arc<Mutex<HashMap<String, String>>>,
}

impl Names {
    fn there(&self, name: &str) -> String {
        let Some(key) = (self.change)(name) else {
            return name.to_owned();
        };
        let mut known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
        known.insert(key.clone(), name.to_owned());
        key
    }

    fn back(&self, key: &str) -> String {
        let known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
        known.get(key).map_or(key, String::as_str).to_owned()
    }

    fn change(value: &mut Value, change: impl Fn(&str) -> String) {
        if let Value::String(text) = value {
            *text = change(text);
        }
    }

    fn keys(&self, keys: &[Key]) -> Vec<Key> {
        let change = |key: &Key| match key {
            Key::Text(name) => Key::Text(self.there(name)),
            other => other.clone(),
        };
        keys.iter().map(change).collect()
    }

    fn condition(&self, condition: &mut Condition) {
        let condition = match condition {
            Condition::And(parts) | Condition::Or(parts) => {
                return parts.iter_mut().for_each(|part| self.condition(part));
            }
            Condition::Not(part) => return self.condition(part),
            Condition::Field(condition) => condition,
        };
        if !condition.field.as_ref().is_some_and(crate::Field::is_key) {
            return;
        }
        let there = |value: &mut Value| Self::change(value, |name| self.there(name));
        match &mut condition.test {
            Test::Eq(value) | Test::Ne(value) => there(value),
            Test::In(values) | Test::NotIn(values) => values.iter_mut().for_each(there),
            _ => {}
        }
    }

    fn record_back(&self, mut record: StoredRecord, definition: &Definition) -> StoredRecord {
        if let Some(value) = record.values.get_mut(definition.key().storage_name()) {
            Self::change(value, |key| self.back(key));
        }
        record
    }
}

/// The store with other text keys.
pub(super) struct KeyedStore<'a> {
    store: &'a dyn VectorStore,
    names: Names,
}

impl<'a> KeyedStore<'a> {
    pub(super) fn new(store: &'a dyn VectorStore, change: KeyOf) -> Self {
        let known = Arc::default();
        let names = Names { change, known };
        Self { store, names }
    }
}

impl VectorStore for KeyedStore<'_> {
    fn collection(
        &self,
        name: &str,
        definition: Arc<Definition>,
    ) -> Result<Arc<dyn RawCollection>> {
        let is_text = *definition.key_type() == FieldType::Text;
        let raw = self.store.collection(name, definition)?;
        if !is_text {
            return Ok(raw);
        }
        let names = self.names.clone();
        Ok(Arc::new(Keyed { raw, names }))
    }

    fn list_collections<'a>(
        &'a self,
        provider_options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<Vec<String>>> {
        self.store.list_collections(provider_options)
    }

    fn collection_exists<'a>(
        &'a self,
        name: &'a str,
        provider_options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<bool>> {
        self.store.collection_exists(name, provider_options)
    }

    fn delete_collection<'a>(
        &'a self,
        name: &'a str,
        provider_options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<()>> {
        self.store.delete_collection(name, provider_options)
    }
}

struct Keyed {
    raw: Arc<dyn RawCollection>,
    names: Names,
}

impl RawCollection for Keyed {
    fn name(&self) -> &str {
        self.raw.name()
    }

    fn definition(&self) -> &Arc<Definition> {
        self.raw.definition()
    }

    fn capabilities(&self) -> &Capabilities {
        self.raw.capabilities()
    }

    fn key_json_schema(&self) -> Result<Value> {
        self.raw.key_json_schema()
    }

    fn exists<'a>(&'a self, provider_options: &'a JsonMap) -> BoxFuture<'a, Result<bool>> {
        self.raw.exists(provider_options)
    }

    fn ensure_exists<'a>(&'a self, provider_options: &'a JsonMap) -> BoxFuture<'a, Result<()>> {
        self.raw.ensure_exists(provider_options)
    }

    fn ensure_deleted<'a>(&'a self, provider_options: &'a JsonMap) -> BoxFuture<'a, Result<()>> {
        self.raw.ensure_deleted(provider_options)
    }

    fn upsert<'a>(
        &'a self,
        mut records: Vec<StoredRecord>,
        provider_options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<Vec<Key>>> {
        let key = self.definition().key().storage_name();
        for record in &mut records {
            if let Some(value) = record.values.get_mut(key) {
                Names::change(value, |name| self.names.there(name));
            }
        }
        Box::pin(async move {
            let keys = self.raw.upsert(records, provider_options).await?;
            let back = |key| match key {
                Key::Text(key) => Key::Text(self.names.back(&key)),
                other => other,
            };
            Ok(keys.into_iter().map(back).collect())
        })
    }

    fn get<'a>(
        &'a self,
        keys: &'a [Key],
        include_vectors: bool,
        provider_options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<Vec<StoredRecord>>> {
        Box::pin(async move {
            let keys = self.names.keys(keys);
            let records = self
                .raw
                .get(&keys, include_vectors, provider_options)
                .await?;
            let back = |record| self.names.record_back(record, self.definition());
            Ok(records.into_iter().map(back).collect())
        })
    }

    fn list<'a>(
        &'a self,
        mut request: ListRequest,
        provider_options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<Vec<StoredRecord>>> {
        if let Some(filter) = &mut request.filter {
            self.names.condition(filter);
        }
        Box::pin(async move {
            let records = self.raw.list(request, provider_options).await?;
            let back = |record| self.names.record_back(record, self.definition());
            Ok(records.into_iter().map(back).collect())
        })
    }

    fn delete<'a>(
        &'a self,
        keys: &'a [Key],
        provider_options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            let keys = self.names.keys(keys);
            self.raw.delete(&keys, provider_options).await
        })
    }

    fn search<'a>(
        &'a self,
        mut request: RawSearch,
        provider_options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<SearchResults<StoredRecord>>> {
        if let Some(filter) = &mut request.filter {
            self.names.condition(filter);
        }
        Box::pin(async move {
            let found = self.raw.search(request, provider_options).await?;
            let names = self.names.clone();
            let definition = Arc::clone(self.definition());
            Ok(found.map_results(move |result| {
                let result = result?;
                let record = names.record_back(result.record, &definition);
                Ok(SearchResult::new(record, result.score))
            }))
        })
    }
}

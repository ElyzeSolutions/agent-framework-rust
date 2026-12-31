//! One collection of the store in memory.

use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use agent_framework_core::BoxFuture;
use agent_framework_types::{Error, ErrorKind, JsonMap, Result};
use serde::Deserialize;
use serde_json::Value;
use uuid::Uuid;

use super::STORE;
use super::score::Scorer;
use crate::definition::{Definition, Field, FieldType};
use crate::filter::{Condition, compare_values};
use crate::json::read_options;
use crate::key::Key;
use crate::store::{
    Capabilities, ListRequest, Order, RawCollection, RawSearch, SearchResult, SearchResults,
    StoredRecord,
};

/// Only plain changes happen under a lock, so the data is whole even when a thread has panicked.
pub(super) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// This store has no options.
pub(super) fn no_options(options: &JsonMap) -> Result<()> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct None {}
    read_options::<None>(options).map(drop)
}

/// The records of one name. All clients of the name share it.
#[derive(Debug)]
pub(super) struct State {
    fields: Vec<Field>,
    /// `None`: nobody has made the collection yet.
    records: Mutex<Option<Records>>,
}

/// The records in the order in which they came.
#[derive(Debug, Default)]
struct Records {
    next: u64,
    places: HashMap<Key, u64>,
    records: BTreeMap<u64, StoredRecord>,
}

impl Records {
    /// A record that replaces another one keeps its place.
    fn insert(&mut self, key: Key, record: StoredRecord) {
        let place = *self.places.entry(key).or_insert(self.next);
        self.next += 1;
        self.records.insert(place, record);
    }

    fn get(&self, key: &Key) -> Option<&StoredRecord> {
        self.records.get(self.places.get(key)?)
    }

    fn remove(&mut self, key: &Key) {
        if let Some(place) = self.places.remove(key) {
            self.records.remove(&place);
        }
    }
}

impl State {
    pub(super) fn new(definition: &Definition) -> Self {
        Self {
            fields: definition.fields().to_vec(),
            records: Mutex::new(None),
        }
    }

    pub(super) fn has_fields_of(&self, definition: &Definition) -> bool {
        self.fields == definition.fields()
    }

    pub(super) fn exists(&self) -> bool {
        lock(&self.records).is_some()
    }

    pub(super) fn delete(&self) {
        *lock(&self.records) = None;
    }
}

/// One collection.
#[derive(Debug)]
pub(super) struct InMemoryCollection {
    pub(super) name: String,
    pub(super) definition: Arc<Definition>,
    pub(super) capabilities: Capabilities,
    pub(super) state: Arc<State>,
}

impl InMemoryCollection {
    fn use_records<R>(&self, work: impl FnOnce(&mut Records) -> Result<R>) -> Result<R> {
        let mut records = lock(&self.state.records);
        let records = records.as_mut().ok_or_else(|| {
            Error::new(
                ErrorKind::Integration,
                format!("Collection '{}' does not exist.", self.name),
            )
        })?;
        work(records)
    }

    fn write(&self, new: Vec<StoredRecord>) -> Result<Vec<Key>> {
        // All keys first: a mistake in one record must write nothing.
        let mut keyed = Vec::with_capacity(new.len());
        for mut record in new {
            let key = match record.key(&self.definition)? {
                Some(key) => key,
                None => self.make_key()?,
            };
            record.set_key(&key, &self.definition);
            keyed.push((key, record));
        }
        self.use_records(|records| {
            let keys = keyed.iter().map(|(key, _)| key.clone()).collect();
            for (key, record) in keyed {
                records.insert(key, record);
            }
            Ok(keys)
        })
    }

    fn make_key(&self) -> Result<Key> {
        let field = self.definition.key();
        if !field.is_auto_generated() {
            return Err(Error::new(
                ErrorKind::InvalidValue,
                format!("Record is missing key field '{}'.", field.name()),
            ));
        }
        Ok(match self.definition.key_type() {
            FieldType::Uuid => Key::Uuid(Uuid::new_v4()),
            _ => Key::Text(Uuid::new_v4().to_string()),
        })
    }

    fn list(&self, request: &ListRequest) -> Result<Vec<StoredRecord>> {
        check_filter(request.filter.as_ref())?;
        self.use_records(|records| {
            let mut found = Vec::new();
            for record in records.records.values() {
                if fits(request.filter.as_ref(), record)? {
                    found.push(record);
                }
            }
            for (field, order) in request.order_by.iter().rev() {
                sort(&mut found, field, *order)?;
            }
            let page = found.into_iter().skip(request.skip).take(request.top);
            Ok(page
                .map(|record| copy(record, request.include_vectors))
                .collect())
        })
    }

    fn search(&self, request: &RawSearch) -> Result<SearchResults<StoredRecord>> {
        let needs = |what: &str| {
            Error::new(
                ErrorKind::InvalidValue,
                format!("{STORE} vector search requires {what}."),
            )
        };
        let query = request.vector.as_ref();
        let query = query.ok_or_else(|| needs("a query vector or embedding generator"))?;
        let field = request.vector_field(&self.definition);
        let (field, settings) = field.ok_or_else(|| needs("a vector field"))?;
        check_filter(request.filter.as_ref())?;
        let scorer = Scorer::new(query, &settings.metric)?;
        let mut found = self.use_records(|records| {
            let mut found = Vec::new();
            for record in records.records.values() {
                if !fits(request.filter.as_ref(), record)? {
                    continue;
                }
                let Some(vector) = record.vectors.get(field.storage_name()) else {
                    continue;
                };
                let score = scorer
                    .score(vector)
                    .map_err(|error| self.name_record(&error, record, field.storage_name()))?;
                let threshold = request.score_threshold;
                if threshold.is_none_or(|threshold| scorer.metric().reaches(score, threshold)) {
                    found.push((score, copy(record, request.include_vectors)));
                }
            }
            Ok(found)
        })?;
        found.sort_by(|(left, _), (right, _)| {
            let order = left.total_cmp(right);
            if scorer.metric().bigger_is_better() {
                order.reverse()
            } else {
                order
            }
        });
        let metadata = [("in_memory_total_count".to_owned(), found.len().into())];
        let page = found.into_iter().skip(request.skip).take(request.top);
        let page = page.map(|(score, record)| SearchResult::new(record, score));
        Ok(SearchResults::new(page.collect()).with_metadata(metadata.into_iter().collect()))
    }

    fn name_record(&self, error: &Error, record: &StoredRecord, field: &str) -> Error {
        let key = record.key(&self.definition).ok().flatten();
        let key = key.map_or_else(String::new, |key| key.to_string());
        Error::new(
            error.kind(),
            format!(
                "Record '{key}' has an invalid vector in field '{field}': {}",
                error.message()
            ),
        )
    }
}

fn copy(record: &StoredRecord, include_vectors: bool) -> StoredRecord {
    if include_vectors {
        return record.clone();
    }
    StoredRecord {
        values: record.values.clone(),
        ..StoredRecord::default()
    }
}

/// Says no before the first record: so an empty collection gives the same answer as a full one.
fn check_filter(filter: Option<&Condition>) -> Result<()> {
    filter.map_or(Ok(()), |filter| filter.check_local(STORE))
}

fn fits(filter: Option<&Condition>, record: &StoredRecord) -> Result<bool> {
    filter.map_or(Ok(true), |filter| filter.matches(&record.values))
}

/// The order of equal records stays, so a list can sort by several fields one after the other.
fn sort(records: &mut [&StoredRecord], field: &Field, order: Order) -> Result<()> {
    let first = records.iter().find_map(|record| value_of(record, field));
    // A sort must not meet two values without an order. All values that have an order with the first one have one with each other.
    let has_order = |record: &&StoredRecord| match (first, value_of(record, field)) {
        (Some(first), Some(value)) => compare_values(first, value, field).is_some(),
        _ => true,
    };
    if !records.iter().all(has_order) {
        return Err(Error::new(
            ErrorKind::InvalidValue,
            format!("Records cannot be ordered by field '{}'.", field.name()),
        ));
    }
    records.sort_by(
        |left, right| match (value_of(left, field), value_of(right, field)) {
            (Some(left), Some(right)) => {
                let ordering = compare_values(left, right, field).unwrap_or(Ordering::Equal);
                match order {
                    Order::Ascending => ordering,
                    Order::Descending => ordering.reverse(),
                }
            }
            (left, right) => right.is_some().cmp(&left.is_some()),
        },
    );
    Ok(())
}

/// The value, when it is not null.
fn value_of<'a>(record: &'a StoredRecord, field: &Field) -> Option<&'a Value> {
    let value = record.values.get(field.storage_name());
    value.filter(|value| !value.is_null())
}

impl RawCollection for InMemoryCollection {
    fn name(&self) -> &str {
        &self.name
    }

    fn definition(&self) -> &Arc<Definition> {
        &self.definition
    }

    fn capabilities(&self) -> &Capabilities {
        &self.capabilities
    }

    fn exists<'a>(&'a self, provider_options: &'a JsonMap) -> BoxFuture<'a, Result<bool>> {
        Box::pin(async move { no_options(provider_options).map(|()| self.state.exists()) })
    }

    fn ensure_exists<'a>(&'a self, provider_options: &'a JsonMap) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            no_options(provider_options)?;
            lock(&self.state.records).get_or_insert_default();
            Ok(())
        })
    }

    fn ensure_deleted<'a>(&'a self, provider_options: &'a JsonMap) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            no_options(provider_options)?;
            self.state.delete();
            Ok(())
        })
    }

    fn upsert<'a>(
        &'a self,
        records: Vec<StoredRecord>,
        provider_options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<Vec<Key>>> {
        Box::pin(async move {
            no_options(provider_options)?;
            self.write(records)
        })
    }

    fn get<'a>(
        &'a self,
        keys: &'a [Key],
        include_vectors: bool,
        provider_options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<Vec<StoredRecord>>> {
        Box::pin(async move {
            no_options(provider_options)?;
            self.use_records(|records| {
                let found = keys.iter().filter_map(|key| records.get(key));
                Ok(found.map(|record| copy(record, include_vectors)).collect())
            })
        })
    }

    fn list<'a>(
        &'a self,
        request: ListRequest,
        provider_options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<Vec<StoredRecord>>> {
        Box::pin(async move {
            no_options(provider_options)?;
            Self::list(self, &request)
        })
    }

    fn delete<'a>(
        &'a self,
        keys: &'a [Key],
        provider_options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            no_options(provider_options)?;
            self.use_records(|records| {
                for key in keys {
                    records.remove(key);
                }
                Ok(())
            })
        })
    }

    fn search<'a>(
        &'a self,
        request: RawSearch,
        provider_options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<SearchResults<StoredRecord>>> {
        Box::pin(async move {
            no_options(provider_options)?;
            Self::search(self, &request)
        })
    }
}

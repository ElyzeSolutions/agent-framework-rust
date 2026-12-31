//! The typed collection that a program uses.

mod codec;
mod embed;
mod options;
mod search;

use agent_framework_core::share;
use std::collections::HashMap;
use std::marker::PhantomData;
use std::sync::Arc;

use agent_framework_core::telemetry::{features, mark_feature_used};
use agent_framework_types::{Error, ErrorKind, JsonMap, Result};
use serde::Serialize;
use serde::de::DeserializeOwned;

pub use options::{EmbeddingChoice, Generate, GetOptions, List, Search, UpsertOptions};
pub use search::VectorSearch;

use crate::definition::Definition;
use crate::embedding::EmbeddingClient;
use crate::filter::to_condition;
use crate::key::Key;
use crate::store::{ListRequest, RawCollection, StoredRecord, VectorStore};

/// A type that a collection can hold: any type with serde. A `serde_json::Map` works too, for records without an own type.
///
/// Its JSON names are the names of the definition. A JSON field that is not in the definition is not stored.
pub trait Record: Serialize + DeserializeOwned + Send + Sync + 'static {}

impl<T: Serialize + DeserializeOwned + Send + Sync + 'static> Record for T {}

/// The records of one collection in a store.
///
/// A clone is the same collection.
pub struct Collection<T> {
    raw: Arc<dyn RawCollection>,
    embedder: Option<Arc<dyn EmbeddingClient>>,
    record: PhantomData<fn() -> T>,
}

impl<T> Clone for Collection<T> {
    fn clone(&self) -> Self {
        Self {
            raw: Arc::clone(&self.raw),
            embedder: self.embedder.clone(),
            record: PhantomData,
        }
    }
}

impl<T: Record> Collection<T> {
    /// Opens a collection of a store. Without a name it is the one of the definition. It makes no request.
    ///
    /// # Errors
    ///
    /// There is no name, or the definition does not fit the store.
    pub fn open<'n>(
        store: &(impl VectorStore + ?Sized),
        name: impl Into<Option<&'n str>>,
        definition: impl Into<Arc<Definition>>,
    ) -> Result<Self> {
        let definition = definition.into();
        let named = Arc::clone(&definition);
        let Some(name) = name.into().or_else(|| named.collection_name()) else {
            return Err(Error::new(
                ErrorKind::InvalidValue,
                "A collection name is required when the model definition does not provide one.",
            ));
        };
        let raw = store.collection(name, definition)?;
        raw.capabilities().check(raw.definition())?;
        Ok(Self::new(raw))
    }

    /// Uses a collection that a store has opened.
    #[must_use]
    pub fn new(raw: Arc<dyn RawCollection>) -> Self {
        Self {
            raw,
            embedder: None,
            record: PhantomData,
        }
    }

    /// Sets the client that makes the vectors. A vector field can have its own one.
    #[must_use]
    pub fn with_embedder(mut self, client: impl EmbeddingClient + 'static) -> Self {
        self.embedder = Some(share(client, |it| it));
        self
    }

    /// The name of the collection.
    #[must_use]
    pub fn name(&self) -> &str {
        self.raw.name()
    }

    /// The fields.
    #[must_use]
    pub fn definition(&self) -> &Arc<Definition> {
        self.raw.definition()
    }

    /// The collection of the store, for example to give options to [`RawCollection::ensure_exists`].
    #[must_use]
    pub fn raw(&self) -> &Arc<dyn RawCollection> {
        &self.raw
    }

    /// True when the collection is there.
    ///
    /// # Errors
    ///
    /// The store failed.
    pub async fn exists(&self) -> Result<bool> {
        mark_feature_used(features::VECTOR_STORES);
        self.raw.exists(&JsonMap::new()).await
    }

    /// Makes the collection when it is not there.
    ///
    /// # Errors
    ///
    /// The store failed.
    pub async fn ensure_exists(&self) -> Result<()> {
        mark_feature_used(features::VECTOR_STORES);
        self.raw.ensure_exists(&JsonMap::new()).await
    }

    /// Deletes the collection with its records. No error when it is not there.
    ///
    /// # Errors
    ///
    /// The store failed.
    pub async fn ensure_deleted(&self) -> Result<()> {
        mark_feature_used(features::VECTOR_STORES);
        self.raw.ensure_deleted(&JsonMap::new()).await
    }

    /// Writes records, and makes their vectors. A record with the same key is replaced. Gives the keys in the order of the records.
    ///
    /// A mistake in one record writes nothing. When the database fails in the middle, some records can be written.
    ///
    /// # Errors
    ///
    /// A record does not fit the definition, or the embedding client or the store failed.
    pub async fn upsert(&self, records: &[T]) -> Result<Vec<Key>> {
        self.upsert_with(records, &UpsertOptions::default()).await
    }

    /// The same, with options.
    ///
    /// # Errors
    ///
    /// The same as [`upsert`](Self::upsert), or the options do not fit the definition.
    pub async fn upsert_with(&self, records: &[T], options: &UpsertOptions) -> Result<Vec<Key>> {
        mark_feature_used(features::VECTOR_STORES);
        if records.is_empty() {
            return Ok(Vec::new());
        }
        let context = || format!("Error upserting records into collection '{}'", self.name());
        let stored = self
            .to_stored(records, options)
            .await
            .map_err(|error| wrap(error, &context()))?;
        self.upsert_stored(stored, &options.provider_options).await
    }

    /// Two records with the same key in one batch: the last one wins, as if they came one after the other. Many databases refuse such a
    /// batch, so the store gets only the last one.
    async fn upsert_stored(
        &self,
        records: Vec<StoredRecord>,
        provider_options: &JsonMap,
    ) -> Result<Vec<Key>> {
        let count = records.len();
        let mut places = Vec::with_capacity(count);
        let mut place_of = HashMap::new();
        let mut unique: Vec<StoredRecord> = Vec::with_capacity(count);
        for record in records {
            let place = match record.key(self.definition())? {
                Some(key) => *place_of.entry(key).or_insert(unique.len()),
                None => unique.len(),
            };
            match unique.get_mut(place) {
                Some(earlier) => *earlier = record,
                None => unique.push(record),
            }
            places.push(place);
        }
        let sent = unique.len();
        let context = format!("Error upserting records into collection '{}'", self.name());
        let keys = self.raw.upsert(unique, provider_options).await;
        let keys = keys.map_err(|error| wrap(error, &context))?;
        if keys.len() != sent {
            return Err(Error::new(
                ErrorKind::IntegrationInvalidResponse,
                format!(
                    "Expected {sent} upserted keys, but the store returned {}.",
                    keys.len()
                ),
            ));
        }
        Ok(places
            .iter()
            .filter_map(|place| keys.get(*place).cloned())
            .collect())
    }

    /// Reads records by key, in the order of the keys. A key without a record gives nothing.
    ///
    /// # Errors
    ///
    /// A key has the wrong type, or the store failed.
    pub async fn get<K: Into<Key>>(&self, keys: impl IntoIterator<Item = K>) -> Result<Vec<T>> {
        self.get_with(keys, &GetOptions::default()).await
    }

    /// The same, with options.
    ///
    /// # Errors
    ///
    /// A key has the wrong type, or the store failed.
    pub async fn get_with<K: Into<Key>>(
        &self,
        keys: impl IntoIterator<Item = K>,
        options: &GetOptions,
    ) -> Result<Vec<T>> {
        mark_feature_used(features::VECTOR_STORES);
        let keys = self.read_keys(keys)?;
        if keys.is_empty() {
            return Ok(Vec::new());
        }
        let records = self
            .raw
            .get(&keys, options.include_vectors, &options.provider_options)
            .await
            .map_err(|error| wrap(error, &self.read_context()))?;
        self.read_stored(records, options.include_vectors)
    }

    /// Reads records by a filter, without a search.
    ///
    /// # Errors
    ///
    /// The filter or the order has a mistake, or the store failed.
    pub async fn list(&self, list: List) -> Result<Vec<T>> {
        let include_vectors = list.include_vectors;
        let records = self.list_stored(list).await?;
        self.read_stored(records, include_vectors)
    }

    pub(crate) async fn list_stored(&self, list: List) -> Result<Vec<StoredRecord>> {
        mark_feature_used(features::VECTOR_STORES);
        check_top(list.top)?;
        let definition = self.definition();
        let order_by = list.order_by.into_iter().map(|(name, order)| {
            let field = definition.field(&name).ok_or_else(|| {
                Error::new(
                    ErrorKind::InvalidValue,
                    format!("Order field '{name}' is not part of the vector store definition."),
                )
            })?;
            Ok((field.clone(), order))
        });
        let request = ListRequest {
            filter: match &list.filter {
                Some(filter) => Some(to_condition(filter, definition)?),
                None => None,
            },
            top: list.top,
            skip: list.skip,
            order_by: order_by.collect::<Result<_>>()?,
            include_vectors: list.include_vectors,
        };
        let records = self.raw.list(request, &list.provider_options).await;
        records.map_err(|error| wrap(error, &self.read_context()))
    }

    /// Deletes records. A key without a record is no error.
    ///
    /// # Errors
    ///
    /// A key has the wrong type, or the store failed.
    pub async fn delete<K: Into<Key>>(&self, keys: impl IntoIterator<Item = K>) -> Result<()> {
        self.delete_with(keys, &JsonMap::new()).await
    }

    /// The same, with options for the store.
    ///
    /// # Errors
    ///
    /// A key has the wrong type, or the store failed.
    pub async fn delete_with<K: Into<Key>>(
        &self,
        keys: impl IntoIterator<Item = K>,
        provider_options: &JsonMap,
    ) -> Result<()> {
        mark_feature_used(features::VECTOR_STORES);
        let keys = self.read_keys(keys)?;
        if keys.is_empty() {
            return Ok(());
        }
        let context = || format!("Error deleting records from collection '{}'", self.name());
        let deleted = self.raw.delete(&keys, provider_options).await;
        deleted.map_err(|error| wrap(error, &context()))
    }

    fn read_context(&self) -> String {
        format!("Error getting records from collection '{}'", self.name())
    }

    fn read_keys<K: Into<Key>>(&self, keys: impl IntoIterator<Item = K>) -> Result<Vec<Key>> {
        let ty = self.definition().key_type();
        let keys = keys.into_iter();
        keys.map(|key| key.into().into_type(ty)).collect()
    }
}

fn check_top(top: usize) -> Result<()> {
    if top == 0 {
        return Err(Error::new(
            ErrorKind::InvalidValue,
            "top must be greater than zero.",
        ));
    }
    Ok(())
}

/// An error that already says who made the mistake stays as it is. Any other one says what the framework was doing.
pub(crate) fn wrap(error: Error, context: &str) -> Error {
    match error.kind() {
        ErrorKind::InvalidValue
        | ErrorKind::InvalidType
        | ErrorKind::InvalidArguments
        | ErrorKind::Unsupported
        | ErrorKind::Integration
        | ErrorKind::IntegrationInvalidAuth
        | ErrorKind::IntegrationInvalidResponse
        | ErrorKind::Cancelled
        | ErrorKind::TimedOut => error,
        _ => {
            let message = format!("{context}: {}", error.message());
            Error::new(ErrorKind::Integration, message).with_source(error)
        }
    }
}

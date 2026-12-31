//! The operations of one collection.

use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_vectors::store::{
    Capabilities, ListRequest, RawCollection, RawSearch, SearchResult, SearchResults, StoredRecord,
    partly_written,
};
use agent_framework_vectors::{Definition, Key};
use redis::{Value, cmd, pipe};
use uuid::Uuid;

use super::names::CollectionNames;
use super::record::{self, Encoded};
use super::schema;
use super::store::begin;
use super::{RECORDS_AT_ONCE, invalid, search};
use crate::RedisConnection;
use crate::error::{Failure, wrong};
use crate::index::{self, Schema, Storage};

pub(super) struct RedisCollection {
    connection: RedisConnection,
    name: String,
    index: String,
    storage: Storage,
    definition: Arc<Definition>,
    capabilities: Capabilities,
    schema: Schema,
}

/// What a server must have. The words of the server do not say it.
fn not_made(error: Error) -> Error {
    let text = format!(
        "Redis vector index initialization failed. It requires Redis Search with INDEXMISSING and INDEXEMPTY, and RedisJSON for JSON storage. {}",
        error.message()
    );
    Error::new(error.kind(), text).with_source(error)
}

impl RedisCollection {
    pub(super) fn new(
        connection: RedisConnection,
        name: &str,
        names: CollectionNames,
        storage: Storage,
        definition: Arc<Definition>,
    ) -> Result<Self> {
        Ok(Self {
            schema: schema::index_of(&definition, &names, storage)?,
            connection,
            name: name.to_owned(),
            index: names.index,
            storage,
            definition,
            capabilities: schema::capabilities(),
        })
    }

    /// The key in the server.
    fn place(&self, key: &Key) -> Result<String> {
        match key {
            Key::Text(key) if !key.is_empty() => Ok(format!("{}{key}", self.schema.prefix)),
            _ => wrong("Redis record keys must be nonempty strings."),
        }
    }

    fn places(&self, keys: &[Key]) -> Result<Vec<String>> {
        keys.iter().map(|key| self.place(key)).collect()
    }

    /// True when the index is there. Another index with this name is an error.
    async fn check(&self) -> Result<bool> {
        let found = index::read(&self.connection, &self.index).await?;
        let Some(found) = found else {
            return Ok(false);
        };
        if found.schema.as_ref() == Some(&self.schema) {
            return Ok(true);
        }
        wrong(format!(
            "Redis index '{}' has an incompatible schema or document prefix.",
            self.index
        ))
    }

    /// Others can delete or replace the index at each time, so each operation looks first.
    async fn require(&self) -> Result<()> {
        if self.check().await? {
            return Ok(());
        }
        Err(Error::new(
            ErrorKind::Integration,
            "Redis collection does not exist; call ensure_exists() first.",
        ))
    }

    async fn create(&self) -> Result<()> {
        if self.storage == Storage::Json {
            // It changes nothing, and it fails on a server without JSON.
            let mut probe = cmd("JSON.TYPE");
            probe.arg(format!("{}_af_capability_probe", self.schema.prefix));
            let answer: Result<Value, Failure> = self.connection.ask(probe.arg("$")).await;
            answer.map_err(|failure| not_made(failure.into()))?;
        }
        let found = index::read(&self.connection, &self.index).await;
        if found.map_err(|failure| not_made(failure.into()))?.is_none() {
            let create = self.schema.create(&self.index);
            let made: Result<Value, Failure> = self.connection.ask(&create).await;
            if let Err(failure) = made {
                // Somebody else can be faster. Then the index is there.
                return match self.check().await {
                    Ok(false) => Err(not_made(failure.into())),
                    found => found.map(drop),
                };
            }
        }
        self.require().await
    }

    async fn remove(&self) -> Result<()> {
        if self.check().await? {
            index::delete(&self.connection, &self.index).await?;
        }
        Ok(())
    }

    async fn write(&self, mut records: Vec<StoredRecord>) -> Result<Vec<Key>> {
        // The whole batch is checked before the first record is written.
        let mut keys = Vec::with_capacity(records.len());
        let mut changes = Vec::with_capacity(records.len());
        for record in &mut records {
            let key = if let Some(key) = record.key(&self.definition)? {
                key
            } else {
                let key = Key::Text(Uuid::new_v4().to_string());
                record.set_key(&key, &self.definition);
                key
            };
            let encoded = record::encode(record, &self.definition, self.storage)?;
            changes.push((self.place(&key)?, encoded));
            keys.push(key);
        }
        if changes.is_empty() {
            return Ok(keys);
        }
        self.require().await?;
        let mut written = 0;
        for part in changes.chunks(RECORDS_AT_ONCE) {
            let mut change = pipe();
            change.atomic();
            for (place, record) in part {
                match record {
                    Encoded::Hash(entries) => {
                        // An entry of the old record must not stay.
                        change.cmd("DEL").arg(place).ignore();
                        change.cmd("HSET").arg(place);
                        for (name, value) in entries {
                            change.arg(name).arg(value);
                        }
                        change.ignore();
                    }
                    Encoded::Json(document) => {
                        let set = change.cmd("JSON.SET").arg(place);
                        set.arg("$").arg(document).ignore();
                    }
                }
            }
            let done: Result<(), Failure> = self.connection.ask(&change).await;
            done.map_err(|failure| partly_written(failure.into(), written, changes.len()))?;
            written += part.len();
        }
        Ok(keys)
    }

    /// The records at these places. `None`: there is no record.
    async fn read(&self, places: &[String], vectors: bool) -> Result<Vec<Option<StoredRecord>>> {
        let fields = record::wanted(&self.definition, vectors);
        let mut records = Vec::with_capacity(places.len());
        for part in places.chunks(RECORDS_AT_ONCE) {
            let mut look = pipe();
            match self.storage {
                Storage::Hash => {
                    // Without the transaction somebody could delete a record between its two answers.
                    look.atomic();
                    for place in part {
                        look.cmd("EXISTS").arg(place);
                        look.cmd("HMGET").arg(place);
                        for field in &fields {
                            look.arg(field.storage_name());
                        }
                    }
                    let found: Vec<Value> = self.connection.ask(&look).await?;
                    let (pairs, _) = found.as_chunks::<2>();
                    for [is_there, values] in pairs {
                        let is_there = *is_there != Value::Int(0);
                        let values = is_there.then(|| record::values_of(values));
                        let record = values
                            .map(|values| record::from_hash(&fields, values?))
                            .transpose()?;
                        records.push(record);
                    }
                }
                Storage::Json => {
                    for place in part {
                        look.cmd("JSON.GET").arg(place);
                        for field in &fields {
                            look.arg(record::path_of(field));
                        }
                    }
                    let found: Vec<Option<Vec<u8>>> = self.connection.ask(&look).await?;
                    for answer in found {
                        let record = answer.map(|answer| record::from_json(&fields, &answer));
                        records.push(record.transpose()?);
                    }
                }
            }
        }
        if records.len() != places.len() {
            return invalid("Redis did not answer for each record.");
        }
        Ok(records)
    }

    async fn find(&self, request: &RawSearch) -> Result<SearchResults<StoredRecord>> {
        let (command, about) = search::near(&self.index, request, &self.definition, self.storage)?;
        self.require().await?;
        let answer: Vec<Value> = self.connection.ask(&command).await?;
        let found = search::distances(&answer, &self.schema.prefix)?;
        let (places, scores): (Vec<_>, Vec<_>) = found.into_iter().unzip();
        let records = self.read(&places, request.include_vectors).await?;
        // A record can go away between the search and the read. Its score goes with it.
        let results = records.into_iter().zip(scores);
        let results = results.filter_map(|(record, score)| Some(SearchResult::new(record?, score)));
        Ok(SearchResults::new(results.collect()).with_metadata(about))
    }
}

impl RawCollection for RedisCollection {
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
        Box::pin(async move {
            begin(provider_options)?;
            let found = index::read(&self.connection, &self.index).await?;
            Ok(found.is_some())
        })
    }

    fn ensure_exists<'a>(&'a self, provider_options: &'a JsonMap) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            begin(provider_options)?;
            self.create().await
        })
    }

    fn ensure_deleted<'a>(&'a self, provider_options: &'a JsonMap) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            begin(provider_options)?;
            self.remove().await
        })
    }

    fn upsert<'a>(
        &'a self,
        records: Vec<StoredRecord>,
        provider_options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<Vec<Key>>> {
        Box::pin(async move {
            begin(provider_options)?;
            self.write(records).await
        })
    }

    fn get<'a>(
        &'a self,
        keys: &'a [Key],
        include_vectors: bool,
        provider_options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<Vec<StoredRecord>>> {
        Box::pin(async move {
            begin(provider_options)?;
            let places = self.places(keys)?;
            if places.is_empty() {
                return Ok(Vec::new());
            }
            self.require().await?;
            let records = self.read(&places, include_vectors).await?;
            Ok(records.into_iter().flatten().collect())
        })
    }

    fn list<'a>(
        &'a self,
        request: ListRequest,
        provider_options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<Vec<StoredRecord>>> {
        Box::pin(async move {
            begin(provider_options)?;
            let command = search::list(&self.index, &request, &self.definition, self.storage)?;
            self.require().await?;
            let answer: Vec<Value> = self.connection.ask(&command).await?;
            let places = search::keys(&answer, &self.schema.prefix)?;
            let records = self.read(&places, request.include_vectors).await?;
            Ok(records.into_iter().flatten().collect())
        })
    }

    fn delete<'a>(
        &'a self,
        keys: &'a [Key],
        provider_options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            begin(provider_options)?;
            let places = self.places(keys)?;
            if places.is_empty() {
                return Ok(());
            }
            self.require().await?;
            for part in places.chunks(RECORDS_AT_ONCE) {
                let _: u64 = self.connection.ask(cmd("DEL").arg(part)).await?;
            }
            Ok(())
        })
    }

    fn search<'a>(
        &'a self,
        request: RawSearch,
        provider_options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<SearchResults<StoredRecord>>> {
        Box::pin(async move {
            begin(provider_options)?;
            self.find(&request).await
        })
    }
}

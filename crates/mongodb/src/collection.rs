//! The operations of one collection.

use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_types::{JsonMap, Result};
use agent_framework_vectors::store::{
    Capabilities, ListRequest, Order, RawCollection, RawSearch, SearchResults, StoredRecord,
};
use agent_framework_vectors::{Definition, FieldType, Key, read_options};
use mongodb::Database;
use mongodb::bson::{Bson, Document, doc};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::driver::{self, ID, Writes, name_of};
use crate::index::{self, VectorIndex};
use crate::schema::{self, VectorPlace, can_filter, object_id};
use crate::{STORE, filter, no_options, record, search, unsupported, wrong};

/// The server takes more, but one command with so many records already takes some time.
const RECORDS_AT_ONCE: usize = 10_000;

/// The options of `upsert`. `null` is the same as no option.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct UpsertOptions {
    ordered: Option<bool>,
    bypass_document_validation: Option<bool>,
}

pub(crate) struct MongoCollection {
    database: Database,
    collection: mongodb::Collection<Document>,
    definition: Arc<Definition>,
    capabilities: Capabilities,
    vectors: Vec<VectorPlace>,
}

impl MongoCollection {
    pub(crate) fn new(database: Database, name: &str, definition: Arc<Definition>) -> Result<Self> {
        Ok(Self {
            vectors: schema::check(name, &definition)?,
            collection: database.collection(name),
            database,
            definition,
            capabilities: schema::capabilities(),
        })
    }

    async fn create(&self, options: &JsonMap) -> Result<()> {
        let patience = index::patience(options)?;
        driver::create_collection(STORE, &self.database, self.collection.name()).await?;
        let Some(patience) = patience else {
            return Ok(());
        };
        let indexes = self.vectors.iter();
        let indexes =
            indexes.map(|place| VectorIndex::new(&self.collection, place, &self.definition));
        let indexes: Vec<_> = indexes.collect();
        // The server builds all of them at the same time.
        for index in &indexes {
            index.ensure().await?;
        }
        for index in &indexes {
            index.wait(patience).await?;
        }
        Ok(())
    }

    async fn write(&self, records: &[StoredRecord], options: &JsonMap) -> Result<Vec<Key>> {
        let options: UpsertOptions = read_options(options)?;
        let mut writes = Writes::new(RECORDS_AT_ONCE);
        writes.ordered = options.ordered.unwrap_or(true);
        writes.bypass_document_validation = options.bypass_document_validation;
        let mut keys = Vec::with_capacity(records.len());
        let mut documents = Vec::with_capacity(records.len());
        for (position, record) in records.iter().enumerate() {
            let (key, document) = record::encode(record, &self.definition)?;
            documents.push(driver::encode(STORE, &document, position)?);
            keys.push(key);
        }
        let name = self.collection.name();
        driver::replace_all(STORE, &self.database, name, &documents, writes).await?;
        Ok(keys)
    }

    fn ids(&self, keys: &[Key]) -> Result<Vec<Bson>> {
        let ty = self.definition.key_type();
        keys.iter().map(|key| record::id_of(key, ty)).collect()
    }

    fn decode(&self, documents: Vec<Document>, vectors: bool) -> Result<Vec<StoredRecord>> {
        let documents = documents.into_iter();
        documents
            .map(|document| driver::decode_record(STORE, document, &self.definition, vectors))
            .collect()
    }

    async fn read(&self, keys: &[Key], vectors: bool) -> Result<Vec<StoredRecord>> {
        let ids = self.ids(keys)?;
        let hidden = record::projection(&self.definition, vectors);
        let found = driver::read_keys(STORE, &self.collection, &ids, hidden).await?;
        self.decode(found, vectors)
    }

    async fn list_all(&self, request: &ListRequest) -> Result<Vec<StoredRecord>> {
        let filter = match &request.filter {
            Some(filter) => doc! { "$expr": filter::translate(filter)? },
            None => Document::new(),
        };
        let sort = order(request)?;
        let Ok(skip) = u64::try_from(search::count(request.skip)?) else {
            return wrong("skip must not be negative.");
        };
        let hidden = record::projection(&self.definition, request.include_vectors);
        let cursor = self.collection.find(filter).projection(hidden).sort(sort);
        let cursor = cursor.skip(skip).limit(search::count(request.top)?).await;
        let found = driver::read_all(STORE, cursor).await?;
        self.decode(found, request.include_vectors)
    }

    async fn find(
        &self,
        request: &RawSearch,
        options: &JsonMap,
    ) -> Result<SearchResults<StoredRecord>> {
        let stages = search::pipeline(request, options, &self.definition, &self.vectors)?;
        let cursor = self.collection.aggregate(stages).await;
        let found = driver::read_all(STORE, cursor).await?.into_iter();
        let results = found
            .map(|document| search::result(document, &self.definition, request.include_vectors));
        Ok(SearchResults::new(results.collect::<Result<_>>()?))
    }
}

/// The order of a list. The key comes last, so that the pages fit together.
fn order(request: &ListRequest) -> Result<Document> {
    let mut sort = Document::new();
    for (field, order) in &request.order_by {
        let ty = field.ty().unwrap_or(&FieldType::Json);
        if !field.is_key() && !can_filter(ty) {
            return unsupported(format!(
                "MongoDB deterministic ordering does not support declared type '{ty}'."
            ));
        }
        let direction = match order {
            Order::Ascending => 1,
            Order::Descending => -1,
        };
        // The first one counts.
        sort.entry(name_of(field)).or_insert(Bson::Int32(direction));
    }
    sort.entry(ID).or_insert(Bson::Int32(1));
    Ok(sort)
}

impl RawCollection for MongoCollection {
    fn name(&self) -> &str {
        self.collection.name()
    }

    fn definition(&self) -> &Arc<Definition> {
        &self.definition
    }

    fn capabilities(&self) -> &Capabilities {
        &self.capabilities
    }

    fn key_json_schema(&self) -> Result<Value> {
        let ty = self.definition.key_type();
        if *ty == object_id() {
            return Ok(json!({ "type": "string", "pattern": "^[0-9a-fA-F]{24}$" }));
        }
        Key::json_schema(ty)
    }

    fn exists<'a>(&'a self, provider_options: &'a JsonMap) -> BoxFuture<'a, Result<bool>> {
        Box::pin(async move {
            no_options(provider_options)?;
            driver::collection_exists(STORE, &self.database, self.collection.name()).await
        })
    }

    fn ensure_exists<'a>(&'a self, provider_options: &'a JsonMap) -> BoxFuture<'a, Result<()>> {
        Box::pin(self.create(provider_options))
    }

    fn ensure_deleted<'a>(&'a self, provider_options: &'a JsonMap) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            no_options(provider_options)?;
            driver::delete_collection(STORE, &self.database, self.collection.name()).await
        })
    }

    fn upsert<'a>(
        &'a self,
        records: Vec<StoredRecord>,
        provider_options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<Vec<Key>>> {
        Box::pin(async move { self.write(&records, provider_options).await })
    }

    fn get<'a>(
        &'a self,
        keys: &'a [Key],
        include_vectors: bool,
        provider_options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<Vec<StoredRecord>>> {
        Box::pin(async move {
            no_options(provider_options)?;
            self.read(keys, include_vectors).await
        })
    }

    fn list<'a>(
        &'a self,
        request: ListRequest,
        provider_options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<Vec<StoredRecord>>> {
        Box::pin(async move {
            no_options(provider_options)?;
            self.list_all(&request).await
        })
    }

    fn delete<'a>(
        &'a self,
        keys: &'a [Key],
        provider_options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            no_options(provider_options)?;
            driver::delete_keys(STORE, &self.collection, &self.ids(keys)?).await
        })
    }

    fn search<'a>(
        &'a self,
        request: RawSearch,
        provider_options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<SearchResults<StoredRecord>>> {
        Box::pin(async move { self.find(&request, provider_options).await })
    }
}

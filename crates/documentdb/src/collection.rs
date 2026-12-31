//! The operations of one collection.

use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_mongodb::driver::{self, ID, Writes, name_of};
use agent_framework_types::{JsonMap, Result};
use agent_framework_vectors::store::{
    Capabilities, ListRequest, Order, RawCollection, RawSearch, SearchResult, SearchResults,
    StoredRecord,
};
use agent_framework_vectors::{Definition, FieldType, Key, read_options};
use serde::Deserialize;

use crate::index::{self, Index, VectorIndex};
use crate::mongodb::bson::{Bson, Document, doc};
use crate::mongodb::{self, Database};
use crate::schema::{self, SCORE};
use crate::{STORE, filter, no_options, record, search, unsupported, wrong};

/// The service takes no more.
const RECORDS_AT_ONCE: usize = 25_000;

/// The options of `ensure_exists`. `null` is the same as no option.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct EnsureOptions {
    create_indexes: Option<bool>,
    max_time_ms: Option<i64>,
}

pub(crate) struct DocumentDbCollection {
    database: Database,
    collection: mongodb::Collection<Document>,
    definition: Arc<Definition>,
    capabilities: Capabilities,
    vectors: Vec<VectorIndex>,
}

impl DocumentDbCollection {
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
        let options: EnsureOptions = read_options(options)?;
        let limit = search::time_limit(options.max_time_ms)?;
        let name = self.collection.name();
        driver::create_collection(STORE, &self.database, name).await?;
        if !options.create_indexes.unwrap_or(true) {
            return Ok(());
        }
        let data = self.definition.data().filter(|field| field.is_indexed());
        let data = data.map(|field| Index::filter(name, field.storage_name()));
        let indexes: Vec<_> = self.vectors.iter().map(Index::Vector).chain(data).collect();
        index::ensure(&self.database, name, &indexes, limit).await
    }

    async fn write(&self, records: &[StoredRecord]) -> Result<Vec<Key>> {
        let mut keys = Vec::with_capacity(records.len());
        let mut documents = Vec::with_capacity(records.len());
        for (position, record) in records.iter().enumerate() {
            let (key, document) = record::encode(record, &self.definition)?;
            documents.push(driver::encode(STORE, &document, position)?);
            keys.push(key);
        }
        let name = self.collection.name();
        let writes = Writes::new(RECORDS_AT_ONCE);
        driver::replace_all(STORE, &self.database, name, &documents, writes).await?;
        Ok(keys)
    }

    fn decode(&self, documents: Vec<Document>, vectors: bool) -> Result<Vec<StoredRecord>> {
        let documents = documents.into_iter();
        documents
            .map(|document| record::decode(document, &self.definition, vectors))
            .collect()
    }

    async fn read(&self, keys: &[Key], vectors: bool) -> Result<Vec<StoredRecord>> {
        let ids = keys
            .iter()
            .map(record::id_of)
            .collect::<Result<Vec<Bson>>>()?;
        let shown = record::projection(&self.definition, vectors, false);
        let found = driver::read_keys(STORE, &self.collection, &ids, shown).await?;
        self.decode(found, vectors)
    }

    async fn list_all(&self, request: &ListRequest) -> Result<Vec<StoredRecord>> {
        let filter = request.filter.as_ref().map(filter::translate);
        let filter = filter.transpose()?.unwrap_or_default();
        let sort = order(request)?;
        let Ok(skip) = u64::try_from(search::count(request.skip)?) else {
            return wrong("skip must not be negative.");
        };
        let shown = record::projection(&self.definition, request.include_vectors, false);
        let cursor = self.collection.find(filter).projection(shown);
        let cursor = cursor.sort(sort).skip(skip);
        let cursor = cursor.limit(search::count(request.top)?).await;
        let found = driver::read_all(STORE, cursor).await?;
        self.decode(found, request.include_vectors)
    }

    async fn find(
        &self,
        request: &RawSearch,
        options: &JsonMap,
    ) -> Result<SearchResults<StoredRecord>> {
        let search = search::prepare(request, options, &self.definition, &self.vectors)?;
        let mut cursor = self.collection.aggregate(search.stages);
        if let Some(limit) = search.limit {
            cursor = cursor.max_time(limit);
        }
        let found = driver::read_all(STORE, cursor.await).await?;
        let mut results = Vec::with_capacity(found.len());
        for mut document in found {
            let score = driver::take_score(STORE, &mut document, SCORE)?;
            let record = record::decode(document, &self.definition, request.include_vectors)?;
            results.push(SearchResult::new(record, score));
        }
        Ok(SearchResults::new(results).with_metadata(search.metadata))
    }
}

/// The order of a list. The key comes last, so that the pages fit together.
fn order(request: &ListRequest) -> Result<Document> {
    use FieldType::{Bool, DateTime, Float, Integer, Text};
    let mut sort = Document::new();
    for (field, order) in &request.order_by {
        let ty = field.ty().unwrap_or(&FieldType::Json);
        if !matches!(ty, Text | Integer | Float | Bool | DateTime) {
            return unsupported(format!(
                "Azure DocumentDB cannot order by a field of the type '{ty}'."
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

impl RawCollection for DocumentDbCollection {
    fn name(&self) -> &str {
        self.collection.name()
    }

    fn definition(&self) -> &Arc<Definition> {
        &self.definition
    }

    fn capabilities(&self) -> &Capabilities {
        &self.capabilities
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
        Box::pin(async move {
            no_options(provider_options)?;
            self.write(&records).await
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
            let ids = keys.iter().map(record::id_of).collect::<Result<Vec<_>>>()?;
            driver::delete_keys(STORE, &self.collection, &ids).await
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

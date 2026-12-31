//! The operations of one index.

use std::collections::HashMap;
use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_vectors::store::http::Call;
use agent_framework_vectors::store::{
    Capabilities, ListRequest, Order, RawCollection, RawSearch, SearchMode, SearchResult,
    SearchResults, StoredRecord,
};
use agent_framework_vectors::{Definition, Key};
use http::Method;
use serde_json::{Value, json};

use crate::connection::{SearchConnection, invalid, path};
use crate::documents;
use crate::filter::{text_literal, translate};
use crate::index::{IndexOptions, Schema};
use crate::search::{SearchOptions, body};
use crate::store::no_options;

/// So many keys go into one filter.
const KEYS: usize = 100;
const MAX_SKIP: usize = 100_000;

pub(crate) struct SearchCollection {
    pub(crate) connection: SearchConnection,
    pub(crate) name: String,
    pub(crate) definition: Arc<Definition>,
    pub(crate) capabilities: Capabilities,
    pub(crate) schema: Schema,
    pub(crate) options: IndexOptions,
}

fn wrong<T>(text: impl Into<String>) -> Result<T> {
    Err(Error::new(ErrorKind::InvalidValue, text))
}

impl SearchCollection {
    fn index(&self) -> String {
        path("indexes", &self.name)
    }

    fn check_not_alias(&self) -> Result<()> {
        if self.options.is_alias() {
            return Err(Error::new(
                ErrorKind::Unsupported,
                "Index lifecycle operations through an alias are not supported.",
            ));
        }
        Ok(())
    }

    async fn is_there(&self) -> Result<bool> {
        let kind = if self.options.is_alias() {
            "aliases"
        } else {
            "indexes"
        };
        let found = self.connection.read(path(kind, &self.name)).await?;
        Ok(found.is_some())
    }

    async fn create(&self) -> Result<()> {
        self.check_not_alias()?;
        if self.is_there().await? {
            return Ok(());
        }
        let index = self
            .schema
            .index(&self.name, &self.definition, &self.options)?;
        let call = Call::new(Method::POST, "indexes").body(index);
        match self.connection.send(call).await {
            // Another program made it in this moment.
            Err(error) if error.status() == Some(409) => Ok(()),
            Err(error) => Err(error.into()),
            Ok(_) => Ok(()),
        }
    }

    /// Sends a search and reads all pages of its answer.
    async fn documents(&self, body: JsonMap, top: usize) -> Result<Vec<JsonMap>> {
        let mut body = Value::Object(body);
        let mut found = Vec::new();
        loop {
            let path = format!("{}/docs/search.post.search", self.index());
            let call = Call::new(Method::POST, path).body(body.clone());
            let call = self.connection.identify(call).await?;
            let mut answer = self.connection.send(call).await?.body;
            let Some(Value::Array(page)) = answer.get_mut("value").map(Value::take) else {
                return Err(invalid("has no list of documents").into());
            };
            let is_empty = page.is_empty();
            for document in page {
                let Value::Object(document) = document else {
                    return Err(invalid("has a document that is not an object").into());
                };
                found.push(document);
            }
            let next = answer
                .get_mut("@search.nextPageParameters")
                .map(Value::take);
            match next {
                Some(next @ Value::Object(_)) if found.len() < top => {
                    // The reader would ask for ever.
                    if is_empty || next == body {
                        return Err(invalid("repeats a page").into());
                    }
                    body = next;
                }
                _ => break,
            }
        }
        found.truncate(top);
        Ok(found)
    }

    async fn read(&self, keys: &[Key], vectors: bool) -> Result<Vec<StoredRecord>> {
        let select = self.schema.select(vectors)?;
        let names = keys.iter().map(documents::check_key);
        let names = names.collect::<Result<Vec<_>>>()?;
        let key_name = self.definition.key().storage_name();
        let mut found = HashMap::new();
        // A search and not a lookup: it respects the rights of the person, and one request reads many keys.
        for part in names.chunks(KEYS) {
            let filter = part
                .iter()
                .map(|key| format!("{key_name} eq {}", text_literal(key)));
            let filter = filter.collect::<Vec<_>>().join(" or ");
            let body = JsonMap::from_iter([
                ("search".to_owned(), json!("*")),
                ("filter".to_owned(), json!(filter)),
                ("select".to_owned(), json!(select)),
                ("top".to_owned(), json!(KEYS)),
            ]);
            for document in self.documents(body, KEYS).await? {
                let key = document.get(key_name).and_then(Value::as_str);
                let key = key.ok_or_else(|| invalid("has a document without a key"))?;
                let key = key.to_owned();
                found.insert(key, documents::decode(document, &self.definition)?);
            }
        }
        let records = names.iter().filter_map(|key| found.get(*key).cloned());
        Ok(records.collect())
    }

    async fn list_all(&self, request: ListRequest) -> Result<Vec<StoredRecord>> {
        if request.skip > MAX_SKIP {
            return wrong(format!("Azure AI Search skip cannot exceed {MAX_SKIP}."));
        }
        let mut body = JsonMap::from_iter([
            ("search".to_owned(), json!("*")),
            (
                "select".to_owned(),
                json!(self.schema.select(request.include_vectors)?),
            ),
            ("top".to_owned(), json!(request.top)),
            ("skip".to_owned(), json!(request.skip)),
        ]);
        let mut order = Vec::new();
        for (field, direction) in &request.order_by {
            let name = field.storage_name();
            if !self.schema.field(name).is_some_and(|it| it.is_sortable) {
                return wrong(format!(
                    "Ordering field '{}' must be configured sortable.",
                    field.name()
                ));
            }
            let direction = match direction {
                Order::Ascending => "asc",
                Order::Descending => "desc",
            };
            order.push(format!("{name} {direction}"));
        }
        if !order.is_empty() {
            body.insert("orderby".to_owned(), json!(order.join(",")));
        }
        if let Some(filter) = &request.filter {
            body.insert("filter".to_owned(), json!(translate(filter, &self.schema)?));
        }
        let found = self.documents(body, request.top).await?.into_iter();
        found
            .map(|document| documents::decode(document, &self.definition))
            .collect()
    }

    async fn find(
        &self,
        request: RawSearch,
        options: &JsonMap,
    ) -> Result<SearchResults<StoredRecord>> {
        let options = SearchOptions::read(options)?;
        let body = body(
            &request,
            options,
            &self.definition,
            &self.schema,
            &self.connection,
        )?;
        let found = self.documents(body, request.top).await?.into_iter();
        let results = found.map(|document| {
            let score = document.get("@search.score").and_then(Value::as_f64);
            let score = score.ok_or_else(|| invalid("has a missing or invalid @search.score"))?;
            let record = documents::decode(document, &self.definition)?;
            Ok(SearchResult::new(record, score))
        });
        let results = SearchResults::new(results.collect::<Result<_>>()?);
        let kind = match request.mode {
            SearchMode::KeywordHybrid => "rrf",
            _ => "search_score",
        };
        let metadata = JsonMap::from_iter([("score_kind".to_owned(), json!(kind))]);
        Ok(results.with_metadata(metadata))
    }
}

impl RawCollection for SearchCollection {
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
            no_options(provider_options)?;
            self.is_there().await
        })
    }

    fn ensure_exists<'a>(&'a self, provider_options: &'a JsonMap) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            no_options(provider_options)?;
            self.create().await
        })
    }

    fn ensure_deleted<'a>(&'a self, provider_options: &'a JsonMap) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            no_options(provider_options)?;
            self.check_not_alias()?;
            Ok(self.connection.delete(self.index()).await?)
        })
    }

    fn upsert<'a>(
        &'a self,
        records: Vec<StoredRecord>,
        provider_options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<Vec<Key>>> {
        Box::pin(async move {
            no_options(provider_options)?;
            let (definition, schema) = (&self.definition, &self.schema);
            documents::upload(&self.connection, &self.index(), records, definition, schema).await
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
            self.list_all(request).await
        })
    }

    fn delete<'a>(
        &'a self,
        keys: &'a [Key],
        provider_options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            no_options(provider_options)?;
            let key_name = self.definition.key().storage_name();
            documents::delete(&self.connection, &self.index(), keys, key_name).await
        })
    }

    fn search<'a>(
        &'a self,
        request: RawSearch,
        provider_options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<SearchResults<StoredRecord>>> {
        Box::pin(self.find(request, provider_options))
    }
}

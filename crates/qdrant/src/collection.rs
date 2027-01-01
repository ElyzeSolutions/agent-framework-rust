//! The operations of one collection.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_vectors::store::http::Call;
use agent_framework_vectors::store::{
    Capabilities, Condition, ListRequest, Order, RawCollection, RawSearch, SearchResult,
    SearchResults, StoredRecord, partly_written,
};
use agent_framework_vectors::{Definition, Key, Metric, read_options};
use http::Method;
use serde_json::{Value, json};

use crate::client::{Client, invalid, path, take};
use crate::ensure::{check_written, ensure};
use crate::filter::translate;
use crate::options::{SearchOptions, TimeoutOption, WriteOptions, no_options};
use crate::point;

/// The most points of one request.
const BATCH: usize = 256;

pub(crate) struct QdrantCollection {
    pub(crate) client: Client,
    pub(crate) name: String,
    pub(crate) definition: Arc<Definition>,
    pub(crate) capabilities: Capabilities,
}

fn body<const N: usize>(entries: [(&str, Value); N]) -> JsonMap {
    let entries = entries.into_iter();
    entries
        .map(|(name, value)| (name.to_owned(), value))
        .collect()
}

fn add_filter(body: &mut JsonMap, filter: Option<&Condition>) -> Result<()> {
    if let Some(filter) = filter {
        body.insert("filter".to_owned(), translate(filter)?);
    }
    Ok(())
}

impl QdrantCollection {
    fn points(&self, method: Method, end: &str) -> Call {
        Call::new(method, format!("{}/points{end}", path(&self.name)))
    }

    async fn write(&self, records: &[StoredRecord], options: &JsonMap) -> Result<Vec<Key>> {
        let options: WriteOptions = read_options(options)?;
        let encode = |record| point::encode(record, &self.definition);
        let points = records.iter().map(encode).collect::<Result<Vec<_>>>()?;
        let ids = points.iter().map(|point| point.get("id"));
        let ids =
            ids.map(|id| Key::from_json(id.unwrap_or(&Value::Null), self.definition.key_type()));
        let keys = ids.collect::<Result<Vec<_>>>()?;
        for (index, batch) in points.chunks(BATCH).enumerate() {
            let call = self.points(Method::PUT, "");
            let call = options.apply(body([("points", json!(batch))]), call);
            let result = self.client.send(call).await;
            let result = result.and_then(|result| check_written(&result));
            result.map_err(|error| partly_written(error.into(), index * BATCH, points.len()))?;
        }
        Ok(keys)
    }

    async fn read(
        &self,
        keys: &[Key],
        vectors: bool,
        options: &JsonMap,
    ) -> Result<Vec<StoredRecord>> {
        let options = SearchOptions::for_read(options)?;
        let ids = keys.iter().map(point::id).collect::<Result<Vec<_>>>()?;
        let mut found = HashMap::new();
        for batch in ids.chunks(BATCH) {
            let request = body([
                ("ids", json!(batch)),
                ("with_payload", json!(true)),
                ("with_vector", json!(vectors)),
            ]);
            let call = options.apply(request, self.points(Method::POST, ""));
            for point in points_of(self.client.send(call).await?)? {
                let id = point.get("id").unwrap_or(&Value::Null).to_string();
                found.insert(id, point::decode(point, &self.definition)?);
            }
        }
        // The server gives them in its own order. A key that is there twice gives its record twice.
        let records = ids
            .iter()
            .filter_map(|id| found.get(&id.to_string()).cloned());
        Ok(records.collect())
    }

    async fn list_all(&self, request: ListRequest, options: &JsonMap) -> Result<Vec<StoredRecord>> {
        let options = SearchOptions::for_read(options)?;
        // This is the order in which the server gives the points.
        let is_natural = match request.order_by.as_slice() {
            [] => true,
            [(field, Order::Ascending)] => field.is_key(),
            _ => false,
        };
        if !is_natural {
            return Err(Error::new(
                ErrorKind::Unsupported,
                "Qdrant ordered retrieval is not supported. Omit order_by to use unordered retrieval.",
            ));
        }
        let mut request_body = body([
            ("with_payload", json!(true)),
            ("with_vector", json!(request.include_vectors)),
        ]);
        add_filter(&mut request_body, request.filter.as_ref())?;
        let mut records = Vec::new();
        let mut to_skip = request.skip;
        let mut followed = HashSet::new();
        while records.len() < request.top {
            let wanted = to_skip.saturating_add(request.top - records.len());
            request_body.insert("limit".to_owned(), json!(wanted.min(BATCH)));
            let call = self.points(Method::POST, "/scroll");
            let mut page = self
                .client
                .send(options.apply(request_body.clone(), call))
                .await?;
            let next = take(&mut page, "next_page_offset");
            let points = points_of(take(&mut page, "points"))?;
            let skipped = to_skip.min(points.len());
            to_skip -= skipped;
            for point in points.into_iter().skip(skipped) {
                records.push(point::decode(point, &self.definition)?);
            }
            match next {
                Value::Null => break,
                // The server would give the same pages forever.
                next if !followed.insert(next.to_string()) => {
                    return Err(invalid("repeats a page").into());
                }
                next => request_body.insert("offset".to_owned(), next),
            };
        }
        records.truncate(request.top);
        Ok(records)
    }

    async fn remove(&self, keys: &[Key], options: &JsonMap) -> Result<()> {
        let options: WriteOptions = read_options(options)?;
        let ids = keys.iter().map(point::id).collect::<Result<Vec<_>>>()?;
        for batch in ids.chunks(BATCH) {
            let call = self.points(Method::POST, "/delete");
            let call = options.apply(body([("points", json!(batch))]), call);
            check_written(&self.client.send(call).await?)?;
        }
        Ok(())
    }

    async fn find(
        &self,
        request: RawSearch,
        options: &JsonMap,
    ) -> Result<SearchResults<StoredRecord>> {
        let options: SearchOptions = read_options(options)?;
        let wrong = |text| Error::new(ErrorKind::InvalidValue, text);
        let vector = request.vector.as_ref().ok_or_else(|| {
            wrong("Qdrant search requires a dense vector or a configured embedding generator.")
        })?;
        let (field, vector_field) = request
            .vector_field(&self.definition)
            .ok_or_else(|| wrong("Qdrant search requires a declared vector field."))?;
        let mut search = body([
            ("query", point::encode_vector(vector, field)?),
            ("using", json!(field.storage_name())),
            ("limit", json!(request.top)),
            ("offset", json!(request.skip)),
            ("with_payload", json!(true)),
            ("with_vector", json!(request.include_vectors)),
        ]);
        add_filter(&mut search, request.filter.as_ref())?;
        if let Some(threshold) = request.score_threshold {
            search.insert(
                "score_threshold".to_owned(),
                json!(limit(threshold, &vector_field.metric)),
            );
        }
        let call = options.apply(search, self.points(Method::POST, "/query"));
        let mut answer = self.client.send(call).await?;
        let points = points_of(take(&mut answer, "points"))?;
        let results = points.into_iter().map(|point| {
            let score = point.get("score").and_then(Value::as_f64);
            let score = score.ok_or_else(|| invalid("has a match without a score"))?;
            Ok(SearchResult::new(
                point::decode(point, &self.definition)?,
                score,
            ))
        });
        Ok(SearchResults::new(results.collect::<Result<_>>()?))
    }
}

/// The threshold for the server. It gives only the matches that are better than its threshold, and a program also wants the ones that are as
/// good. So the server gets the next worse number of 32 bits, because it counts with these.
fn limit(threshold: f64, metric: &Metric) -> f32 {
    #[expect(clippy::cast_possible_truncation, reason = "the server does the same")]
    let near = threshold as f32;
    let limit = match metric {
        Metric::EuclideanDistance | Metric::Manhattan if f64::from(near) <= threshold => {
            near.next_up()
        }
        Metric::Default | Metric::CosineSimilarity | Metric::DotProduct
            if f64::from(near) >= threshold =>
        {
            near.next_down()
        }
        // The rounding made it worse already.
        _ => near,
    };
    // JSON has no endless number.
    limit.clamp(f32::MIN, f32::MAX)
}

fn points_of(answer: Value) -> Result<Vec<Value>> {
    match answer {
        Value::Array(points) => Ok(points),
        _ => Err(invalid("has no list of points").into()),
    }
}

impl RawCollection for QdrantCollection {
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
            Ok(self.client.exists(&self.name).await?)
        })
    }

    fn ensure_exists<'a>(&'a self, provider_options: &'a JsonMap) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            let options = read_options(provider_options)?;
            ensure(&self.client, &self.name, &self.definition, options).await
        })
    }

    fn ensure_deleted<'a>(&'a self, provider_options: &'a JsonMap) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            let options: TimeoutOption = read_options(provider_options)?;
            self.client.delete(&self.name, options.timeout).await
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
        Box::pin(self.read(keys, include_vectors, provider_options))
    }

    fn list<'a>(
        &'a self,
        request: ListRequest,
        provider_options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<Vec<StoredRecord>>> {
        Box::pin(self.list_all(request, provider_options))
    }

    fn delete<'a>(
        &'a self,
        keys: &'a [Key],
        provider_options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<()>> {
        Box::pin(self.remove(keys, provider_options))
    }

    fn search<'a>(
        &'a self,
        request: RawSearch,
        provider_options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<SearchResults<StoredRecord>>> {
        Box::pin(self.find(request, provider_options))
    }
}

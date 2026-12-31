//! Queries and batches.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use agent_framework_core::BoxFuture;
use futures_util::future::try_join_all;
use http::{HeaderMap, HeaderValue, Method};
use serde_json::{Value, json};

use super::connection::{Connection, Reply};
use super::create;
use super::path::partition_header;
use super::patience::{Patience, Repeat};
use crate::{
    Container, CosmosError, CosmosErrorKind, ItemResult, Operation, PartitionKey, Query, Scope,
};

/// So many parts of a container are read at the same time.
const PARTS_AT_ONCE: usize = 8;
/// So often a query over all parts starts again when the service moves a part.
const MOST_MOVES: usize = 3;

pub(super) struct RestContainer {
    connection: Arc<Connection>,
    path: String,
    /// The ids of the parts, as they were at the last query over all of them.
    parts: Mutex<Option<Arc<[String]>>>,
}

impl RestContainer {
    pub(super) fn new(connection: Arc<Connection>, path: String) -> Self {
        Self {
            connection,
            path,
            parts: Mutex::default(),
        }
    }

    async fn send(
        &self,
        what: &str,
        method: Method,
        headers: HeaderMap,
        body: Vec<u8>,
        repeat: Repeat,
    ) -> Result<Reply, CosmosError> {
        let mut patience = Patience::new(repeat);
        loop {
            let path = format!("{}/{what}", self.path);
            let answer = self
                .connection
                .send(method.clone(), path, headers.clone(), body.clone())
                .await;
            match answer {
                Ok(reply) => {
                    self.connection.keep_tokens(&self.path, &reply);
                    return Ok(reply);
                }
                // Only the caller can ask for the new parts.
                Err(error)
                    if error.kind() == CosmosErrorKind::Moved && headers.contains_key(PART) =>
                {
                    return Err(error);
                }
                Err(error) => patience.after(error).await?,
            }
        }
    }

    /// All pages of a query, in one partition or in one part of the container.
    async fn pages(&self, query: &Query, part: Option<&str>) -> Result<Vec<Value>, CosmosError> {
        let parameters: Vec<_> = query
            .parameters
            .iter()
            .map(|(name, value)| json!({ "name": name, "value": value }))
            .collect();
        let body = json!({ "query": query.text, "parameters": parameters }).to_string();
        let mut headers = HeaderMap::new();
        headers.insert(IS_QUERY, HeaderValue::from_static("True"));
        headers.insert(http::header::CONTENT_TYPE, QUERY_JSON);
        let page_size = query.page_size.map_or(-1, i64::from);
        headers.insert("x-ms-max-item-count", page_size.into());
        if let Scope::Partition(key) = &query.scope {
            headers.insert(PARTITION, header(&partition_header(key))?);
        }
        if let Some(part) = part {
            headers.insert(PART, header(part)?);
        }
        let mut found = Vec::new();
        loop {
            match self.connection.tokens_for(&self.path, part) {
                Some(tokens) => headers.insert("x-ms-session-token", tokens),
                None => None,
            };
            let body = body.clone().into_bytes();
            let mut reply = self
                .send("docs", Method::POST, headers.clone(), body, Repeat::Always)
                .await?;
            let documents = reply.body.get_mut("Documents").map(Value::take);
            let Some(Value::Array(documents)) = documents else {
                let text = "The answer of Azure Cosmos DB to a query has no documents.";
                return Err(CosmosError::new(CosmosErrorKind::Other, text));
            };
            found.extend(documents);
            let Some(next) = reply.headers.remove("x-ms-continuation") else {
                return Ok(found);
            };
            headers.insert("x-ms-continuation", next);
        }
    }

    fn known_parts(&self) -> Option<Arc<[String]>> {
        let parts = self.parts.lock().unwrap_or_else(PoisonError::into_inner);
        parts.as_ref().map(Arc::clone)
    }

    fn set_parts(&self, parts: Option<Arc<[String]>>) {
        *self.parts.lock().unwrap_or_else(PoisonError::into_inner) = parts;
    }

    async fn read_parts(&self) -> Result<Arc<[String]>, CosmosError> {
        let mut ids = Vec::new();
        let mut headers = HeaderMap::new();
        loop {
            let headers_now = headers.clone();
            let mut reply = self
                .send(
                    "pkranges",
                    Method::GET,
                    headers_now,
                    Vec::new(),
                    Repeat::Always,
                )
                .await?;
            let parts = reply
                .body
                .get("PartitionKeyRanges")
                .and_then(Value::as_array);
            let names = parts.into_iter().flatten().filter_map(|part| {
                let id = part.get("id")?.as_str()?;
                Some(id.to_owned())
            });
            ids.extend(names);
            let Some(next) = reply.headers.remove("x-ms-continuation") else {
                break;
            };
            headers.insert("x-ms-continuation", next);
        }
        if ids.is_empty() {
            let text = "Azure Cosmos DB named no parts of the container.";
            return Err(CosmosError::new(CosmosErrorKind::Other, text));
        }
        let parts: Arc<[String]> = ids.into();
        self.set_parts(Some(Arc::clone(&parts)));
        Ok(parts)
    }

    async fn everywhere(&self, query: &Query) -> Result<Vec<Value>, CosmosError> {
        let parts = match self.known_parts() {
            Some(parts) => parts,
            None => self.read_parts().await?,
        };
        let mut found = Vec::new();
        for some in parts.chunks(PARTS_AT_ONCE) {
            let pages = some.iter().map(|part| self.pages(query, Some(part)));
            found.extend(try_join_all(pages).await?.into_iter().flatten());
        }
        Ok(found)
    }

    async fn run_query(&self, query: &Query) -> Result<Vec<Value>, CosmosError> {
        if matches!(query.scope, Scope::Partition(_)) {
            return self.pages(query, None).await;
        }
        let mut moves = 0;
        loop {
            match self.everywhere(query).await {
                Err(error) if error.kind() == CosmosErrorKind::Moved && moves < MOST_MOVES => {
                    moves += 1;
                    self.set_parts(None);
                }
                answer => return answer,
            }
        }
    }

    async fn run_batch(
        &self,
        partition: &PartitionKey,
        operations: &[Operation],
    ) -> Result<Vec<ItemResult>, CosmosError> {
        let body: Value = operations.iter().map(operation_json).collect();
        let body = body.to_string().into_bytes();
        let mut headers = HeaderMap::new();
        for (name, value) in [
            ("x-ms-cosmos-is-batch-request", "True"),
            ("x-ms-cosmos-batch-atomic", "True"),
            ("x-ms-cosmos-batch-continue-on-error", "False"),
        ] {
            headers.insert(name, HeaderValue::from_static(value));
        }
        headers.insert(PARTITION, header(&partition_header(partition))?);
        let mut patience = Patience::new(Repeat::WhenNothingHappened);
        loop {
            if let Some(tokens) = self.connection.tokens_for(&self.path, None) {
                headers.insert("x-ms-session-token", tokens);
            }
            let reply = self
                .send(
                    "docs",
                    Method::POST,
                    headers.clone(),
                    body.clone(),
                    Repeat::WhenNothingHappened,
                )
                .await?;
            match read_results(reply.body, operations.len()) {
                Ok(results) => return Ok(results),
                Err(error) => patience.after(error).await?,
            }
        }
    }
}

const IS_QUERY: &str = "x-ms-documentdb-isquery";
const PARTITION: &str = "x-ms-documentdb-partitionkey";
const PART: &str = "x-ms-documentdb-partitionkeyrangeid";
const QUERY_JSON: HeaderValue = HeaderValue::from_static("application/query+json");

fn header(text: &str) -> Result<HeaderValue, CosmosError> {
    HeaderValue::from_str(text).map_err(|error| {
        let text = "A partition key has a form that cannot be sent.";
        CosmosError::new(CosmosErrorKind::Invalid, text).with_source(error)
    })
}

fn operation_json(operation: &Operation) -> Value {
    let with_condition = |mut value: Value, etag: &Option<String>| {
        if let (Some(object), Some(etag)) = (value.as_object_mut(), etag) {
            object.insert("ifMatch".into(), etag.as_str().into());
        }
        value
    };
    match operation {
        Operation::Create(document) => {
            json!({ "operationType": "Create", "resourceBody": document })
        }
        Operation::Upsert(document) => {
            json!({ "operationType": "Upsert", "resourceBody": document })
        }
        Operation::Replace {
            id,
            document,
            if_match,
        } => with_condition(
            json!({ "operationType": "Replace", "id": id, "resourceBody": document }),
            if_match,
        ),
        Operation::Read { id, if_match } => {
            with_condition(json!({ "operationType": "Read", "id": id }), if_match)
        }
        Operation::Delete { id } => json!({ "operationType": "Delete", "id": id }),
    }
}

/// The answer has one result for each operation. When one failed, all others say "failed dependency".
fn read_results(body: Value, expected: usize) -> Result<Vec<ItemResult>, CosmosError> {
    let Value::Array(results) = body else {
        return Err(unclear());
    };
    let status = |result: &Value| {
        let status = result.get("statusCode").and_then(Value::as_u64);
        status.and_then(|status| u16::try_from(status).ok())
    };
    let is_cause =
        |result: &Value| status(result).is_some_and(|status| status >= 400 && status != 424);
    if let Some((index, result)) = results
        .iter()
        .enumerate()
        .find(|(_, result)| is_cause(result))
    {
        let number = |name| result.get(name).and_then(Value::as_u64);
        let sub_status = number("substatusCode").or_else(|| number("subStatusCode"));
        let sub_status = sub_status.and_then(|sub| u32::try_from(sub).ok());
        let error = CosmosError::of_status(
            status(result).unwrap_or_default(),
            sub_status.filter(|sub| *sub != 0),
        );
        let wait = number("retryAfterMilliseconds").map(Duration::from_millis);
        return Err(error.with_operation(index).with_retry_after(wait));
    }
    let all_done = results
        .iter()
        .all(|result| status(result).is_some_and(|status| (200..300).contains(&status)));
    if results.len() != expected || !all_done {
        return Err(unclear());
    }
    let read = |mut result: Value| {
        let etag = result.get("eTag").and_then(Value::as_str);
        ItemResult {
            etag: etag.map(Into::into),
            document: result
                .get_mut("resourceBody")
                .map(Value::take)
                .filter(|body| !body.is_null()),
        }
    };
    Ok(results.into_iter().map(read).collect())
}

fn unclear() -> CosmosError {
    let text = "The answer of Azure Cosmos DB to a batch does not fit the batch.";
    CosmosError::new(CosmosErrorKind::Unclear, text)
}

impl Container for RestContainer {
    fn query<'a>(&'a self, query: &'a Query) -> BoxFuture<'a, Result<Vec<Value>, CosmosError>> {
        Box::pin(self.run_query(query))
    }

    fn batch<'a>(
        &'a self,
        partition: &'a PartitionKey,
        operations: &'a [Operation],
    ) -> BoxFuture<'a, Result<Vec<ItemResult>, CosmosError>> {
        Box::pin(self.run_batch(partition, operations))
    }

    fn check(&self) -> BoxFuture<'_, Result<(), CosmosError>> {
        Box::pin(async {
            create::read(&self.connection, &self.path).await?;
            Ok(())
        })
    }
}

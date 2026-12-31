//! What the stores of this crate need from Azure Cosmos DB.
//!
//! [`RestClient`](crate::RestClient) is a ready implementation. A program that uses the SDK of Microsoft can put it behind these
//! traits instead.

use std::borrow::Cow;
use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::JsonMap;
use serde_json::Value;

use crate::CosmosError;

/// One account.
pub trait CosmosClient: Send + Sync {
    /// A container by its name. It sends nothing.
    ///
    /// # Errors
    ///
    /// The name is not possible.
    fn container(&self, database: &str, name: &str) -> Result<Arc<dyn Container>, CosmosError>;

    /// Creates a database when it does not exist.
    fn create_database<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<(), CosmosError>>;

    /// Creates a container when it does not exist. A container with another partition key is an error.
    fn create_container<'a>(
        &'a self,
        database: &'a str,
        spec: &'a ContainerSpec,
    ) -> BoxFuture<'a, Result<Arc<dyn Container>, CosmosError>>;

    /// Reads the description of a database, to see that it exists and that this program may use it.
    fn check_database<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<(), CosmosError>>;

    /// The names of all containers of a database.
    fn containers<'a>(
        &'a self,
        database: &'a str,
    ) -> BoxFuture<'a, Result<Vec<String>, CosmosError>>;

    /// Deletes a container with its documents.
    fn delete_container<'a>(
        &'a self,
        database: &'a str,
        name: &'a str,
    ) -> BoxFuture<'a, Result<(), CosmosError>>;

    /// Ends the work with the account. Later requests fail.
    fn close(&self) -> BoxFuture<'_, ()> {
        Box::pin(std::future::ready(()))
    }
}

/// One container.
///
/// Rules for an implementation:
///
/// - A query returns all pages.
/// - Repeat a batch only when it is sure that the service did nothing. After an unclear answer return
///   [`Unclear`](crate::CosmosErrorKind::Unclear): the caller looks what is there.
/// - A read sees what the same client wrote before.
pub trait Container: Send + Sync {
    /// Runs a query and returns its results in order, and what they cost.
    fn run<'a>(&'a self, query: &'a Query) -> BoxFuture<'a, Result<Answer, CosmosError>>;

    /// Runs a query and returns only its results.
    fn query<'a>(&'a self, query: &'a Query) -> BoxFuture<'a, Result<Vec<Value>, CosmosError>> {
        Box::pin(async move { Ok(self.run(query).await?.results) })
    }

    /// Does all operations in one partition, or none. The result has one entry for each operation.
    fn batch<'a>(
        &'a self,
        partition: &'a PartitionKey,
        operations: &'a [Operation],
    ) -> BoxFuture<'a, Result<Vec<ItemResult>, CosmosError>>;

    /// Reads the description of the container, in the form of the REST API.
    fn describe(&self) -> BoxFuture<'_, Result<Value, CosmosError>>;

    /// Sees that the container exists and that this program may use it.
    fn check(&self) -> BoxFuture<'_, Result<(), CosmosError>> {
        Box::pin(async { self.describe().await.map(drop) })
    }
}

/// The values that choose one logical partition.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PartitionKey(Vec<String>);

impl PartitionKey {
    /// A key with one value.
    pub fn new(value: impl Into<String>) -> Self {
        Self(vec![value.into()])
    }

    /// A hierarchical key, the first level first.
    pub fn levels<T: Into<String>>(values: impl IntoIterator<Item = T>) -> Self {
        Self(values.into_iter().map(Into::into).collect())
    }

    /// The values.
    #[must_use]
    pub fn values(&self) -> &[String] {
        &self.0
    }
}

impl From<&str> for PartitionKey {
    fn from(value: &str) -> Self {
        Self::new(value)
    }
}

/// Where a query looks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Scope {
    /// One logical partition. The service never opens another one.
    Partition(PartitionKey),
    /// The whole container.
    All,
}

/// A query. Values of a caller are always parameters, never a part of the text.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Query {
    /// The text.
    pub text: String,
    /// The parameters, each name with its `@`.
    pub parameters: Vec<(Cow<'static, str>, Value)>,
    /// Where it looks.
    pub scope: Scope,
    /// The largest number of results in one answer of the service.
    pub page_size: Option<u32>,
    /// Which of its results to give. A query over the whole container that has an order or a limit needs it.
    pub rows: Option<Rows>,
}

/// The rows of a query that has `@top` in its text.
///
/// The parameters `@skip` and `@top` are not in [`Query::parameters`]. The container adds them, because the numbers change when it asks
/// each part of itself: then every part gives its first rows, and the container puts them together, leaves out some and cuts the rest.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Rows {
    /// So many rows are left out. `None`: the text has no `@skip`.
    pub skip: Option<u64>,
    /// The most rows.
    pub top: u64,
    /// The order of the text. `None`: it has none.
    pub order: Option<RowOrder>,
}

impl Rows {
    /// These rows of a query.
    #[must_use]
    pub fn new(skip: Option<u64>, top: u64, order: Option<RowOrder>) -> Self {
        Self { skip, top, order }
    }
}

/// How a container puts the rows of its parts together. It must be the order of the text.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct RowOrder {
    /// The name of the value in a row.
    pub field: String,
    /// The biggest value comes first.
    pub is_descending: bool,
}

impl RowOrder {
    /// The order of a field.
    #[must_use]
    pub fn new(field: impl Into<String>, is_descending: bool) -> Self {
        Self {
            field: field.into(),
            is_descending,
        }
    }
}

/// The answer to a query.
#[derive(Debug, Clone, PartialEq, Default)]
#[non_exhaustive]
pub struct Answer {
    /// All results.
    pub results: Vec<Value>,
    /// What the query cost, in request units. `None`: the service said something that is not a number.
    pub request_charge: Option<f64>,
    /// The id of the last request, for the support of Microsoft.
    pub activity_id: Option<String>,
}

impl Answer {
    /// An answer with these results.
    #[must_use]
    pub fn new(results: Vec<Value>) -> Self {
        Self {
            results,
            request_charge: Some(0.0),
            activity_id: None,
        }
    }
}

impl Query {
    /// A query without parameters.
    pub fn new(text: impl Into<String>, scope: Scope) -> Self {
        Self {
            text: text.into(),
            parameters: Vec::new(),
            scope,
            page_size: None,
            rows: None,
        }
    }

    /// Adds a parameter.
    #[must_use]
    pub fn with(mut self, name: impl Into<Cow<'static, str>>, value: impl Into<Value>) -> Self {
        self.parameters.push((name.into(), value.into()));
        self
    }
}

/// One operation of a batch.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Operation {
    /// Adds a document. It fails when the partition has its id.
    Create(JsonMap),
    /// Adds a document, or writes over the one that has its id.
    Upsert(JsonMap),
    /// Writes over a document.
    Replace {
        /// The id.
        id: String,
        /// The new document.
        document: JsonMap,
        /// It fails when the document has another `ETag`.
        if_match: Option<String>,
    },
    /// Reads a document. In a batch with a condition it stops the other operations when the document changed.
    Read {
        /// The id.
        id: String,
        /// It fails when the document has another `ETag`.
        if_match: Option<String>,
    },
    /// Removes a document.
    Delete {
        /// The id.
        id: String,
    },
}

/// What the service says about one operation.
#[derive(Debug, Clone, PartialEq, Default)]
#[non_exhaustive]
pub struct ItemResult {
    /// The new `ETag` of the document.
    pub etag: Option<String>,
    /// The document, for a read.
    pub document: Option<Value>,
}

/// A container that can be created.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct ContainerSpec {
    /// The name.
    pub name: String,
    /// The paths of the partition key, for example `/session_id`. Several paths make a hierarchical key.
    pub partition_key: Vec<String>,
    /// Seconds until a document without an own time disappears. `-1` keeps it, but allows documents an own time.
    pub default_ttl: Option<i64>,
    /// Other properties in the form of the REST API, for example `indexingPolicy`.
    pub properties: JsonMap,
}

impl ContainerSpec {
    /// A container with these paths as its partition key.
    pub fn new(name: impl Into<String>, partition_key: &[&str]) -> Self {
        Self {
            name: name.into(),
            partition_key: partition_key.iter().map(|path| (*path).into()).collect(),
            default_ttl: None,
            properties: JsonMap::new(),
        }
    }
}

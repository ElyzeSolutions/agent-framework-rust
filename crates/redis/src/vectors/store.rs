//! The collections of one namespace.

use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_core::telemetry::{features, mark_feature_used};
use agent_framework_types::{JsonMap, Result};
use agent_framework_vectors::Definition;
use agent_framework_vectors::store::{RawCollection, VectorStore};

use super::collection::RedisCollection;
use super::names::Names;
use super::unsupported;
use crate::RedisConnection;
use crate::error::wrong;
use crate::index::{self, Storage};

/// Collections of vectors in Redis. A clone uses the same connections.
///
/// The server needs Redis Search with `INDEXMISSING` and `INDEXEMPTY`, for example Redis 8.
///
/// ```no_run
/// use agent_framework_redis::{RedisConnection, RedisSettings, RedisStore, Storage};
///
/// # fn run() -> agent_framework_types::Result<()> {
/// let connection = RedisConnection::new(&RedisSettings::from_environment()?)?;
/// let store = RedisStore::new(connection)?.namespace("shop")?.storage(Storage::Json);
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone)]
pub struct RedisStore {
    connection: RedisConnection,
    names: Names,
    storage: Storage,
}

impl RedisStore {
    /// The namespace `default` with hashes.
    ///
    /// # Errors
    ///
    /// The connection uses another database than 0, where Redis Search has no index, or the protocol RESP3.
    pub fn new(connection: RedisConnection) -> Result<Self> {
        index::check_connection(&connection)?;
        Ok(Self {
            connection,
            names: Names::new("default")?,
            storage: Storage::default(),
        })
    }

    /// Uses the collections with this namespace. Two namespaces on one server never see each other.
    ///
    /// # Errors
    ///
    /// The name is empty or longer than 256 bytes.
    pub fn namespace(self, namespace: &str) -> Result<Self> {
        Ok(Self {
            names: Names::new(namespace)?,
            ..self
        })
    }

    /// Sets how the next collections keep their records. A collection that is there has one form for all its records.
    #[must_use]
    pub fn storage(self, storage: Storage) -> Self {
        Self { storage, ..self }
    }

    /// The name of the index of a collection in the server.
    ///
    /// # Errors
    ///
    /// The name is empty or longer than 256 bytes.
    pub fn index_name(&self, collection: &str) -> Result<String> {
        Ok(self.names.of(collection)?.index)
    }

    /// What the key of each record of a collection starts with in the server. The key of the record comes after it.
    ///
    /// # Errors
    ///
    /// The name is empty or longer than 256 bytes.
    pub fn key_prefix(&self, collection: &str) -> Result<String> {
        Ok(self.names.of(collection)?.prefix)
    }
}

/// The start of each operation.
pub(super) fn begin(options: &JsonMap) -> Result<()> {
    if !options.is_empty() {
        return unsupported("The Redis store has no provider options for its operations.");
    }
    mark_feature_used(features::REDIS);
    Ok(())
}

impl VectorStore for RedisStore {
    fn collection(
        &self,
        name: &str,
        definition: Arc<Definition>,
    ) -> Result<Arc<dyn RawCollection>> {
        let names = self.names.of(name)?;
        let connection = self.connection.clone();
        let collection = RedisCollection::new(connection, name, names, self.storage, definition)?;
        Ok(Arc::new(collection))
    }

    fn list_collections<'a>(
        &'a self,
        provider_options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<Vec<String>>> {
        Box::pin(async move {
            begin(provider_options)?;
            let indexes = index::all_indexes(&self.connection).await?;
            let names = indexes.iter();
            let mut names: Vec<_> = names
                .filter_map(|index| self.names.collection_of(index))
                .collect();
            names.sort_unstable();
            Ok(names)
        })
    }

    fn collection_exists<'a>(
        &'a self,
        name: &'a str,
        provider_options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<bool>> {
        Box::pin(async move {
            begin(provider_options)?;
            let names = self.names.of(name)?;
            let found = index::read(&self.connection, &names.index).await?;
            Ok(found.is_some())
        })
    }

    fn delete_collection<'a>(
        &'a self,
        name: &'a str,
        provider_options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            begin(provider_options)?;
            let names = self.names.of(name)?;
            let Some(found) = index::read(&self.connection, &names.index).await? else {
                return Ok(());
            };
            if found.prefix.as_deref() != Some(names.prefix.as_str()) {
                return wrong("Refusing to delete a Redis index with a different document prefix.");
            }
            Ok(index::delete(&self.connection, &names.index).await?)
        })
    }
}

//! One table as a collection.

mod read;
mod search;
mod write;

use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_vectors::store::{
    Capabilities, ListRequest, RawCollection, RawSearch, SearchResults, StoredRecord,
};
use agent_framework_vectors::{Definition, FieldType, Key};

use crate::client::Client;
use crate::dialect::{Dialect, no_options};
use crate::encode::needs_type;
use crate::table::Table;

/// One table.
pub(crate) struct SqlCollection {
    client: Arc<Client>,
    dialect: Arc<dyn Dialect>,
    capabilities: Capabilities,
    table: Table,
}

impl SqlCollection {
    /// Checks all that needs no database.
    pub(crate) fn new(
        client: Arc<Client>,
        dialect: Arc<dyn Dialect>,
        name: &str,
        definition: Arc<Definition>,
    ) -> Result<Self> {
        let capabilities = dialect.capabilities();
        capabilities.check(&definition)?;
        // The store has no own type for a key without one.
        if *definition.key_type() == FieldType::Json {
            return Err(needs_type(definition.key()));
        }
        dialect.check(&definition)?;
        let table = Table::new(name, definition, dialect.as_ref())?;
        Ok(Self {
            client,
            dialect,
            capabilities,
            table,
        })
    }

    async fn create(&self, options: &JsonMap) -> Result<()> {
        let steps = self.dialect.create(&self.table, options)?;
        let mut transaction = self.client.begin().await?;
        let work = async {
            for step in &steps {
                let rows = transaction.query(&step.statement).await?;
                if let (Some(error), true) = (step.needs_row, rows.is_empty()) {
                    return Err(Error::new(ErrorKind::InvalidValue, error));
                }
            }
            Ok(())
        };
        let result = work.await;
        self.client.finish(transaction, result).await
    }
}

impl RawCollection for SqlCollection {
    fn name(&self) -> &str {
        &self.table.name
    }

    fn definition(&self) -> &Arc<Definition> {
        &self.table.definition
    }

    fn capabilities(&self) -> &Capabilities {
        &self.capabilities
    }

    fn exists<'a>(&'a self, provider_options: &'a JsonMap) -> BoxFuture<'a, Result<bool>> {
        Box::pin(async move {
            no_options(provider_options)?;
            let statement = self.dialect.find_table(&self.table.name);
            Ok(!self.client.query(&statement).await?.is_empty())
        })
    }

    fn ensure_exists<'a>(&'a self, provider_options: &'a JsonMap) -> BoxFuture<'a, Result<()>> {
        Box::pin(self.create(provider_options))
    }

    fn ensure_deleted<'a>(&'a self, provider_options: &'a JsonMap) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            no_options(provider_options)?;
            let statement = self.dialect.drop_table(&self.table.text);
            self.client.query(&statement).await.map(drop)
        })
    }

    fn upsert<'a>(
        &'a self,
        records: Vec<StoredRecord>,
        provider_options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<Vec<Key>>> {
        Box::pin(async move {
            no_options(provider_options)?;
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
            no_options(provider_options)?;
            self.read_keys(keys, include_vectors).await
        })
    }

    fn list<'a>(
        &'a self,
        request: ListRequest,
        provider_options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<Vec<StoredRecord>>> {
        Box::pin(async move {
            no_options(provider_options)?;
            self.read_page(&request).await
        })
    }

    fn delete<'a>(
        &'a self,
        keys: &'a [Key],
        provider_options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            no_options(provider_options)?;
            self.remove(keys).await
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

//! The operations of one container.

use std::sync::{Arc, Mutex, PoisonError};

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_vectors::store::{
    Capabilities, ListRequest, Order, RawCollection, RawSearch, SearchResults, StoredRecord,
};
use agent_framework_vectors::{Definition, Field, Key};
use futures_util::{StreamExt, TryStreamExt, stream};

use super::filter::{Parameters, translate};
use super::names::{access, projection};
use super::ready::Database;
use super::schema::{Schema, capabilities};
use super::store::check_name;
use super::{failed, no_options, policy, record, search, unsupported, wrong};
use crate::{
    Container, CosmosError, CosmosErrorKind, Operation, PartitionKey, Query, RowOrder, Rows, Scope,
};

/// So many documents are read at the same time.
const READS_AT_ONCE: usize = 8;

/// A container that was checked, and how many deletions came before.
type Checked = (u64, Arc<dyn Container>);

pub(super) struct CosmosCollection {
    database: Arc<Database>,
    name: String,
    definition: Arc<Definition>,
    capabilities: Capabilities,
    schema: Schema,
    checked: Mutex<Option<Checked>>,
}

/// An error about a document has the number of its operation. Without it the whole container is missing.
fn is_missing_document(error: &CosmosError) -> bool {
    error.kind() == CosmosErrorKind::NotFound && error.operation().is_some()
}

/// The end of the text and the same order for the client.
fn order(order_by: &[(Field, Order)]) -> Result<Option<(String, RowOrder)>> {
    let (field, order) = match order_by {
        [] => return Ok(None),
        [one] => one,
        _ => {
            return unsupported(
                "The Cosmos store supports one order_by field without a composite index.",
            );
        }
    };
    if !field.is_key() && !field.is_indexed() {
        return wrong(format!(
            "Cosmos order_by field '{}' must be an indexed key or data field.",
            field.name()
        ));
    }
    let name = field.storage_name();
    let is_descending = *order == Order::Descending;
    let direction = if is_descending { "DESC" } else { "ASC" };
    let text = format!(" ORDER BY {} {direction}", access(name)?);
    let field = name.to_owned();
    let order = RowOrder {
        field,
        is_descending,
    };
    Ok(Some((text, order)))
}

impl CosmosCollection {
    pub(super) fn new(
        database: Arc<Database>,
        name: &str,
        definition: Arc<Definition>,
    ) -> Result<Self> {
        check_name(name, "container")?;
        Ok(Self {
            database,
            name: name.to_owned(),
            schema: Schema::new(&definition)?,
            definition,
            capabilities: capabilities(),
            checked: Mutex::default(),
        })
    }

    /// Reads the description of the container and compares it with the definition.
    async fn check(&self) -> Result<Result<Arc<dyn Container>, CosmosError>> {
        // Before the request: a deletion that comes now must count.
        let deletions = self.database.deletions(&self.name);
        let container = self.database.container(&self.name)?;
        let description = match container.describe().await {
            Ok(description) => description,
            Err(error) => return Ok(Err(error)),
        };
        policy::check(&description, &self.schema)?;
        let mut checked = self.checked.lock().unwrap_or_else(PoisonError::into_inner);
        *checked = Some((deletions, Arc::clone(&container)));
        Ok(Ok(container))
    }

    fn checked(&self) -> Option<Arc<dyn Container>> {
        let checked = self.checked.lock().unwrap_or_else(PoisonError::into_inner);
        let deletions = self.database.deletions(&self.name);
        let checked = checked.as_ref().filter(|(known, _)| *known == deletions);
        checked.map(|(_, container)| Arc::clone(container))
    }

    /// The container, after one look at its policies.
    async fn container(&self) -> Result<Arc<dyn Container>> {
        if let Some(container) = self.checked() {
            return Ok(container);
        }
        self.database.open().await?;
        self.check().await?.map_err(failed)
    }

    async fn create(&self) -> Result<()> {
        self.database.open().await?;
        match self.check().await? {
            Ok(_) => return Ok(()),
            Err(error) if error.kind() == CosmosErrorKind::NotFound => {}
            Err(error) => return Err(failed(error)),
        }
        let (client, database) = (&self.database.client, &self.database.name);
        let spec = self.schema.container(&self.name);
        client
            .create_container(database, &spec)
            .await
            .map_err(failed)?;
        // Another program can have made it in this moment, with other policies.
        self.check().await?.map(drop).map_err(failed)
    }

    async fn write(&self, records: &[StoredRecord]) -> Result<Vec<Key>> {
        let mut work = Vec::with_capacity(records.len());
        let mut keys = Vec::with_capacity(records.len());
        for (position, record) in records.iter().enumerate() {
            let Some(key) = record.key(&self.definition)? else {
                return wrong("The Cosmos store requires application-provided keys.");
            };
            let partition = PartitionKey::new(record::check_key(&key)?);
            let document = record::encode(record, position, &self.definition, &self.schema)?;
            work.push((partition, [Operation::Upsert(document)]));
            keys.push(key);
        }
        self.change("upsert", &work).await?;
        Ok(keys)
    }

    async fn remove(&self, keys: &[Key]) -> Result<()> {
        let work = keys.iter().map(|key| {
            let id = record::check_key(key)?;
            let operation = Operation::Delete { id: id.to_owned() };
            Ok((PartitionKey::new(id), [operation]))
        });
        let work = work.collect::<Result<Vec<_>>>()?;
        self.change("delete", &work).await
    }

    /// Does one piece of work after the other. Each document is a partition, so no batch can hold two of them.
    async fn change(&self, what: &str, work: &[(PartitionKey, [Operation; 1])]) -> Result<()> {
        let container = self.container().await?;
        for (index, (partition, operation)) in work.iter().enumerate() {
            match container.batch(partition, operation).await {
                Ok(_) => {}
                Err(error) if what == "delete" && is_missing_document(&error) => {}
                Err(error) => {
                    let text = format!(
                        "Cosmos {what} partially completed {index}/{} records; the failure corresponds to input index {index}. Retry with the same application keys. {error}",
                        work.len()
                    );
                    return Err(Error::new(ErrorKind::Integration, text).with_source(error));
                }
            }
        }
        Ok(())
    }

    async fn read_one(
        container: &Arc<dyn Container>,
        id: String,
    ) -> Result<Option<serde_json::Value>> {
        let partition = PartitionKey::new(id.as_str());
        let operation = Operation::Read { id, if_match: None };
        match container.batch(&partition, &[operation]).await {
            Ok(results) => Ok(results.into_iter().next().and_then(|it| it.document)),
            Err(error) if is_missing_document(&error) => Ok(None),
            Err(error) => Err(failed(error)),
        }
    }

    async fn read(&self, keys: &[Key], vectors: bool) -> Result<Vec<StoredRecord>> {
        let keys = keys
            .iter()
            .map(|key| record::check_key(key).map(str::to_owned));
        let keys = keys.collect::<Result<Vec<_>>>()?;
        let container = &self.container().await?;
        let reads = keys.into_iter().map(|id| Self::read_one(container, id));
        // In the order of the keys.
        let found: Vec<_> = stream::iter(reads)
            .buffered(READS_AT_ONCE)
            .try_collect()
            .await?;
        let found = found.into_iter().flatten();
        found
            .map(|document| record::decode(document, &self.definition, vectors))
            .collect()
    }

    async fn list_all(&self, request: ListRequest) -> Result<Vec<StoredRecord>> {
        let mut parameters = Parameters::default();
        let filter = request.filter.as_ref();
        let filter = filter
            .map(|filter| translate(filter, &mut parameters))
            .transpose()?;
        let order = order(&request.order_by)?;
        let fields = self.definition.fields().iter();
        let names = fields
            .filter(|field| request.include_vectors || field.as_vector().is_none())
            .map(Field::storage_name);
        let mut text = format!("SELECT VALUE {} FROM c", projection(names)?);
        if let Some(filter) = filter {
            text = format!("{text} WHERE {filter}");
        }
        if let Some((order, _)) = &order {
            text.push_str(order);
        }
        text.push_str(" OFFSET @skip LIMIT @top");
        let mut query = Query::new(text, Scope::All);
        let parameters = parameters.0.into_iter();
        query
            .parameters
            .extend(parameters.map(|(name, value)| (name.into(), value)));
        query.rows = Some(Rows {
            skip: Some(search::count(request.skip)),
            top: search::count(request.top),
            order: order.map(|(_, order)| order),
        });
        let container = self.container().await?;
        let found = container.query(&query).await.map_err(failed)?.into_iter();
        found
            .map(|document| record::decode(document, &self.definition, request.include_vectors))
            .collect()
    }

    async fn find(
        &self,
        request: RawSearch,
        options: &JsonMap,
    ) -> Result<SearchResults<StoredRecord>> {
        let (query, distance) = search::query(&request, options, &self.definition, &self.schema)?;
        let container = self.container().await?;
        let answer = container.run(&query).await.map_err(failed)?;
        search::results(answer, distance, &request, &self.definition)
    }
}

impl RawCollection for CosmosCollection {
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
            self.database.exists(&self.name).await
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
            self.database.delete(&self.name).await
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

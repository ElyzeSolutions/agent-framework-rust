//! The containers of one database.

use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_vectors::Definition;
use agent_framework_vectors::store::{RawCollection, VectorStore};

use super::collection::CosmosCollection;
use super::ready::Database;
use super::{CosmosSettings, no_options, wrong};
use crate::{CosmosClient, Credential, RestClient};

/// The collections of one database of Azure Cosmos DB. Each collection is a container with the partition key `/id`.
///
/// A clone uses the same connection. Mark a data field with
/// [`Field::indexed`](agent_framework_vectors::Field::indexed) when a filter or an order uses it: the container leaves all other fields
/// out of its index.
///
/// The store reads the policies of a container one time before it uses it, and refuses a container that does not fit the definition. It
/// never changes a container that is there.
///
/// The service keeps whole numbers only up to 2^53. A `VectorHistory` stores times in nanoseconds, so it cannot use this store: take
/// [`CosmosHistory`](crate::CosmosHistory).
#[derive(Debug, Clone)]
pub struct CosmosStore {
    database: Arc<Database>,
}

impl CosmosStore {
    /// Connects with the key of the account. It sends nothing yet.
    ///
    /// # Errors
    ///
    /// The address, the database or the key is missing or not possible.
    pub fn connect(settings: &CosmosSettings) -> Result<Self> {
        // The address and the database first: a program can give a token in place of the key.
        let place = Place::of(settings)?;
        let key = settings.key.as_ref().filter(|key| !key.expose().is_empty());
        let key = key.ok_or_else(|| missing("key"))?;
        place.connect(Credential::key(key.expose())?)
    }

    /// Connects with this credential, for example the token of a managed identity. The key of the settings is not used.
    ///
    /// # Errors
    ///
    /// The address or the database is missing or not possible.
    pub fn connect_with(settings: &CosmosSettings, credential: Credential) -> Result<Self> {
        Place::of(settings)?.connect(credential)
    }

    /// Uses a client of the program.
    ///
    /// # Errors
    ///
    /// The name of the database is not possible.
    pub fn new(client: Arc<dyn CosmosClient>, database: impl Into<String>) -> Result<Self> {
        let database = database.into();
        check_name(&database, "database")?;
        Ok(Self {
            database: Arc::new(Database::new(client, database, false)),
        })
    }

    /// Creates the database before the first use when it is not there. Without it a missing database is an error.
    ///
    /// Call it before you open a collection.
    #[must_use]
    pub fn with_database_creation(self) -> Self {
        let database = &self.database;
        let database = Database::new(Arc::clone(&database.client), database.name.clone(), true);
        Self {
            database: Arc::new(database),
        }
    }

    /// The name of the database.
    #[must_use]
    pub fn database_name(&self) -> &str {
        &self.database.name
    }
}

/// The settings that each connection needs.
struct Place<'a> {
    endpoint: &'a str,
    database: &'a str,
}

fn missing(setting: &str) -> Error {
    let text = format!(
        "The setting '{setting}' is missing. Give it to the settings or set AZURE_COSMOS_{}.",
        setting.to_ascii_uppercase()
    );
    Error::new(ErrorKind::SettingNotFound, text)
}

impl<'a> Place<'a> {
    fn of(settings: &'a CosmosSettings) -> Result<Self> {
        let get = |value: &'a Option<String>, name| {
            let value = value.as_deref().filter(|value| !value.is_empty());
            value.ok_or_else(|| missing(name))
        };
        Ok(Self {
            endpoint: get(&settings.endpoint, "endpoint")?,
            database: get(&settings.database_name, "database_name")?,
        })
    }

    fn connect(self, credential: Credential) -> Result<CosmosStore> {
        let client = RestClient::connect(self.endpoint, credential)?;
        CosmosStore::new(Arc::new(client), self.database)
    }
}

/// The client checks the letters too. This finds the mistake before the first request.
pub(super) fn check_name(name: &str, what: &str) -> Result<()> {
    if (1..=255).contains(&name.chars().count()) {
        return Ok(());
    }
    wrong(format!("Cosmos {what} name must contain 1-255 characters."))
}

impl VectorStore for CosmosStore {
    fn collection(
        &self,
        name: &str,
        definition: Arc<Definition>,
    ) -> Result<Arc<dyn RawCollection>> {
        let database = Arc::clone(&self.database);
        Ok(Arc::new(CosmosCollection::new(database, name, definition)?))
    }

    fn list_collections<'a>(
        &'a self,
        provider_options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<Vec<String>>> {
        Box::pin(async move {
            no_options(provider_options)?;
            let database = &self.database;
            database.open().await?;
            let names = database.client.containers(&database.name).await;
            names.map_err(super::failed)
        })
    }

    fn collection_exists<'a>(
        &'a self,
        name: &'a str,
        provider_options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<bool>> {
        Box::pin(async move {
            no_options(provider_options)?;
            check_name(name, "container")?;
            self.database.exists(name).await
        })
    }

    fn delete_collection<'a>(
        &'a self,
        name: &'a str,
        provider_options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            no_options(provider_options)?;
            check_name(name, "container")?;
            self.database.delete(name).await
        })
    }
}

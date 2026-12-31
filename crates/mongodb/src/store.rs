//! The collections of one database.

use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_types::{JsonMap, Result};
use agent_framework_vectors::Definition;
use agent_framework_vectors::store::{RawCollection, VectorStore};
use mongodb::{Client, Database};

use crate::collection::MongoCollection;
use crate::driver::{self, MongoError, missing_setting};
use crate::{MongoSettings, STORE, no_options, wrong};

/// The collections of one MongoDB database. A clone uses the same connections.
#[derive(Debug, Clone)]
pub struct MongoStore {
    database: Database,
}

impl MongoStore {
    /// Connects to a server. The first operation opens the connection; only an address with `mongodb+srv` asks the DNS now.
    ///
    /// The driver works in the background, so it needs a Tokio runtime.
    ///
    /// # Errors
    ///
    /// The address or the database is missing, or a setting is not possible.
    pub async fn connect(settings: &MongoSettings) -> Result<Self> {
        let uri = settings.uri.as_ref();
        let uri = uri.filter(|uri| !uri.expose().trim().is_empty());
        let uri = uri.ok_or_else(|| missing_setting("MONGODB_", "uri"))?;
        let database = database_name(settings)?;
        let app_name = settings.app_name.clone();
        if let Some(name) = &app_name {
            check_text(name, "app_name")?;
        }
        let client = driver::connect(STORE, uri, |options| {
            if app_name.is_some() {
                options.app_name = app_name;
            }
            Ok(())
        });
        Ok(Self::new(client.await?.database(database)))
    }

    /// Uses a client of the program. Of the settings, only `database_name` counts.
    ///
    /// # Errors
    ///
    /// The database is missing or not possible.
    pub fn with_client(client: &Client, settings: &MongoSettings) -> Result<Self> {
        Ok(Self::new(client.database(database_name(settings)?)))
    }

    /// Uses a database of a client of the program, with its settings for reads and writes.
    #[must_use]
    pub fn new(database: Database) -> Self {
        Self { database }
    }

    /// The database.
    #[must_use]
    pub fn database(&self) -> &Database {
        &self.database
    }
}

fn check_text(text: &str, name: &str) -> Result<()> {
    if text.trim().is_empty() || text.contains('\0') {
        return wrong(format!(
            "{name} must be a non-empty string without NUL characters."
        ));
    }
    Ok(())
}

fn database_name(settings: &MongoSettings) -> Result<&str> {
    let name = settings.database_name.as_deref();
    let name = name.filter(|name| !name.trim().is_empty());
    let name = name.ok_or_else(|| missing_setting("MONGODB_", "database_name"))?;
    check_text(name, "database_name")?;
    Ok(name)
}

/// The rules of the server for a name.
fn check_name(name: &str) -> Result<()> {
    if name.is_empty() || name.contains(['\0', '$']) || name.starts_with("system.") {
        return wrong(
            "A MongoDB collection name must not be empty, must not contain NUL or '$', and must not start with 'system.'.",
        );
    }
    Ok(())
}

impl VectorStore for MongoStore {
    fn collection(
        &self,
        name: &str,
        definition: Arc<Definition>,
    ) -> Result<Arc<dyn RawCollection>> {
        check_name(name)?;
        let database = self.database.clone();
        Ok(Arc::new(MongoCollection::new(database, name, definition)?))
    }

    fn list_collections<'a>(
        &'a self,
        provider_options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<Vec<String>>> {
        Box::pin(async move {
            no_options(provider_options)?;
            let names = self.database.list_collection_names().await;
            Ok(names.map_err(|error| MongoError::of_driver(STORE, error))?)
        })
    }

    fn collection_exists<'a>(
        &'a self,
        name: &'a str,
        provider_options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<bool>> {
        Box::pin(async move {
            no_options(provider_options)?;
            check_name(name)?;
            driver::collection_exists(STORE, &self.database, name).await
        })
    }

    fn delete_collection<'a>(
        &'a self,
        name: &'a str,
        provider_options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            no_options(provider_options)?;
            check_name(name)?;
            driver::delete_collection(STORE, &self.database, name).await
        })
    }
}

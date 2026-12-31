//! The collections of one database.

use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_mongodb::driver::{self, MongoError, missing_setting};
use agent_framework_types::{JsonMap, Result};
use agent_framework_vectors::Definition;
use agent_framework_vectors::store::{RawCollection, VectorStore};
use mongodb::options::{ClientOptions, Tls, TlsOptions};
use mongodb::{Client, Database};

use crate::collection::DocumentDbCollection;
use crate::{DocumentDbSettings, STORE, mongodb, no_options, wrong};

const PREFIX: &str = "AZURE_DOCUMENTDB_";
const APP_NAME: &str = "agent-framework-azure-documentdb";
const LONGEST_APP_NAME: usize = 128;
const LONGEST_DATABASE_NAME: usize = 63;
const LONGEST_COLLECTION_NAME: usize = 255;

/// The collections of one Azure `DocumentDB` database. A clone uses the same connections.
#[derive(Debug, Clone)]
pub struct DocumentDbStore {
    database: Database,
}

impl DocumentDbStore {
    /// Connects to the service, always with TLS. The first operation opens the connection; an address with `mongodb+srv` asks the DNS now.
    ///
    /// The driver works in the background, so it needs a Tokio runtime.
    ///
    /// # Errors
    ///
    /// The address or the database is missing, a setting is not possible, or the connection string switches TLS off.
    pub async fn connect(settings: &DocumentDbSettings) -> Result<Self> {
        let address = settings.connection_string.as_ref();
        let address = address.filter(|address| !address.expose().trim().is_empty());
        let address = address.ok_or_else(|| missing_setting(PREFIX, "connection_string"))?;
        let database = database_name(settings)?;
        let app_name = settings.app_name.as_deref().unwrap_or(APP_NAME);
        if app_name.is_empty() || app_name.len() > LONGEST_APP_NAME || app_name.contains('\0') {
            return wrong("app_name must contain 1-128 UTF-8 bytes and no NUL.");
        }
        let client = driver::connect(STORE, address, |options| prepare(options, app_name));
        Ok(Self::new(client.await?.database(database)))
    }

    /// Uses a client of the program. Of the settings, only `database_name` counts.
    ///
    /// # Errors
    ///
    /// The database is missing or not possible.
    pub fn with_client(client: &Client, settings: &DocumentDbSettings) -> Result<Self> {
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

/// What the service needs from a client.
fn prepare(options: &mut ClientOptions, app_name: &str) -> Result<()> {
    match options.tls {
        Some(Tls::Enabled(_)) => {}
        None => options.tls = Some(Tls::Enabled(TlsOptions::default())),
        Some(Tls::Disabled) => {
            return wrong("Azure DocumentDB needs TLS, but the connection string switches it off.");
        }
    }
    // The service does not know them.
    options.retry_writes = Some(false);
    options.app_name = Some(app_name.to_owned());
    Ok(())
}

fn database_name(settings: &DocumentDbSettings) -> Result<&str> {
    let name = settings.database_name.as_deref();
    let name = name.filter(|name| !name.trim().is_empty());
    let name = name.ok_or_else(|| missing_setting(PREFIX, "database_name"))?;
    if name.len() > LONGEST_DATABASE_NAME {
        return wrong("database_name must contain 1-63 UTF-8 bytes.");
    }
    if name.contains(['/', '\\', '.', '"', '$', '*', '<', '>', ':', '|', '?', '\0']) {
        return wrong("database_name contains a character unsupported by Azure DocumentDB.");
    }
    Ok(name)
}

fn check_name(name: &str) -> Result<()> {
    if name.is_empty() || name.len() > LONGEST_COLLECTION_NAME {
        return wrong("collection_name must contain 1-255 UTF-8 bytes.");
    }
    if name.contains(['\0', '$']) || name.starts_with("system.") {
        return wrong("collection_name contains a reserved Azure DocumentDB name or character.");
    }
    Ok(())
}

impl VectorStore for DocumentDbStore {
    fn collection(
        &self,
        name: &str,
        definition: Arc<Definition>,
    ) -> Result<Arc<dyn RawCollection>> {
        check_name(name)?;
        let database = self.database.clone();
        let collection = DocumentDbCollection::new(database, name, definition)?;
        Ok(Arc::new(collection))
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

#[cfg(test)]
mod tests {
    use agent_framework_types::ErrorKind;

    use super::*;

    /// The driver does not show the options of a client, so this test reads them before.
    #[test]
    fn the_service_gets_what_it_needs() {
        let mut options = ClientOptions::default();
        options.retry_writes = Some(true);
        prepare(&mut options, "name").unwrap();
        assert!(matches!(options.tls, Some(Tls::Enabled(_))));
        assert_eq!(options.retry_writes, Some(false));
        assert_eq!(options.app_name.as_deref(), Some("name"));
        options.tls = Some(Tls::Disabled);
        let error = prepare(&mut options, "name").unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
    }
}

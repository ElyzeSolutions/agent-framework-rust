//! What a program can say about a store before it exists.

use std::path::PathBuf;
use std::sync::Arc;

use agent_framework_core::{Environment, Secret};
use agent_framework_sql::{Database, Places, SqlStore, address};
use agent_framework_types::Result;
use rustls::ClientConfig;

use crate::PostgresStore;
use crate::dialect::Postgres;
use crate::driver::PostgresDatabase;

/// Makes a [`PostgresStore`].
#[derive(Default)]
pub struct PostgresStoreBuilder {
    connection_string: Option<Secret>,
    schema: Option<String>,
    places: Places,
    tls: Option<ClientConfig>,
    database: Option<Arc<dyn Database>>,
}

impl PostgresStoreBuilder {
    /// The address, as `host=... user=...` or as `postgresql://...`. Without it the setting `POSTGRES_CONNECTION_STRING` has it.
    ///
    /// With `sslmode=require` the certificate of the server is always checked. With the default, `prefer`, it is checked when the server
    /// offers TLS.
    #[must_use]
    pub fn connection_string(mut self, address: impl Into<Secret>) -> Self {
        self.connection_string = Some(address.into());
        self
    }

    /// The schema of the tables. It must be there. The default is `public`.
    #[must_use]
    pub fn schema(mut self, schema: impl Into<String>) -> Self {
        self.schema = Some(schema.into());
        self
    }

    /// A file with a line like `POSTGRES_CONNECTION_STRING=...`. It wins over the environment.
    #[must_use]
    pub fn env_file(mut self, path: impl Into<PathBuf>) -> Self {
        self.places.env_file = Some(path.into());
        self
    }

    /// Other variables than the ones of the process.
    #[must_use]
    pub fn environment(mut self, environment: Environment) -> Self {
        self.places.environment = environment;
        self
    }

    /// Own rules for TLS, for example an own root certificate. Without it the store trusts what the operating system trusts.
    #[must_use]
    pub fn tls(mut self, config: ClientConfig) -> Self {
        self.tls = Some(config);
        self
    }

    /// Uses a database of the program, for example around a pool that it has already. The store never closes it, and reads no settings.
    #[must_use]
    pub fn database(mut self, database: Arc<dyn Database>) -> Self {
        self.database = Some(database);
        self
    }

    /// Makes the store. It does not connect.
    ///
    /// # Errors
    ///
    /// There is no address, the address has a mistake, or `PostgreSQL` does not take the name of the schema.
    pub fn build(self) -> Result<PostgresStore> {
        let dialect = Postgres::new(self.schema.unwrap_or_else(|| "public".to_owned()))?;
        if let Some(database) = self.database {
            return Ok(PostgresStore(SqlStore::borrowed(dialect, database)));
        }
        let settings = self.places.settings("POSTGRES_")?;
        let address = address(&settings, "connection_string", self.connection_string)?;
        let database = PostgresDatabase::new(&address, self.tls)?;
        Ok(PostgresStore(SqlStore::new(dialect, Arc::new(database))))
    }
}

//! What a program can say about a store before it exists.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::{BoxFuture, Environment, Secret};
use agent_framework_sql::{Database, Places, SqlStore, address};
use agent_framework_types::Result;

use crate::SqlServerStore;
use crate::dialect::SqlServer;
use crate::driver::{SqlServerDatabase, TokenSource};

/// Makes a [`SqlServerStore`].
#[derive(Default)]
pub struct SqlServerStoreBuilder {
    connection_string: Option<Secret>,
    token: Option<TokenSource>,
    query_timeout: Option<Duration>,
    schema: Option<String>,
    places: Places,
    database: Option<Arc<dyn Database>>,
}

impl SqlServerStoreBuilder {
    /// The address, for example `Server=host,1433;Database=notes;UID=name;PWD=...`. Without it the setting
    /// `SQL_SERVER_CONNECTION_STRING` has it.
    ///
    /// Without `Encrypt` the connection is encrypted, and the certificate of the server is checked.
    #[must_use]
    pub fn connection_string(mut self, address: impl Into<Secret>) -> Self {
        self.connection_string = Some(address.into());
        self
    }

    /// Signs in with a token of Microsoft Entra, instead of a name and a password in the address.
    ///
    /// The store asks for a token for each new connection. The scope is `https://database.windows.net/.default`. Keep a token until it is
    /// old, so that this is fast.
    #[must_use]
    pub fn token(
        mut self,
        source: impl Fn() -> BoxFuture<'static, Result<Secret>> + Send + Sync + 'static,
    ) -> Self {
        self.token = Some(Box::new(source));
        self
    }

    /// The longest silence of the server in one statement. After it the statement is an error. Zero: no limit. The default is 30 seconds.
    #[must_use]
    pub fn query_timeout(mut self, limit: Duration) -> Self {
        self.query_timeout = Some(limit);
        self
    }

    /// The schema of the tables. It must be there. The default is `dbo`.
    #[must_use]
    pub fn schema(mut self, schema: impl Into<String>) -> Self {
        self.schema = Some(schema.into());
        self
    }

    /// A file with a line like `SQL_SERVER_CONNECTION_STRING=...`. It wins over the environment.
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
    /// There is no address, the address has a mistake, or SQL Server does not take the name of the schema.
    pub fn build(self) -> Result<SqlServerStore> {
        let dialect = SqlServer::new(self.schema.unwrap_or_else(|| "dbo".to_owned()))?;
        if let Some(database) = self.database {
            return Ok(SqlServerStore(SqlStore::borrowed(dialect, database)));
        }
        let settings = self.places.settings("SQL_SERVER_")?;
        let address = address(&settings, "connection_string", self.connection_string)?;
        let database = SqlServerDatabase::new(&address, self.token, self.query_timeout)?;
        Ok(SqlServerStore(SqlStore::new(dialect, Arc::new(database))))
    }
}

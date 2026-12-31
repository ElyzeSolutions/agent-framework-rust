//! What a program can say about a store before it exists.

use std::error::Error as StdError;
use std::path::PathBuf;
use std::sync::Arc;

use agent_framework_core::{Environment, Secret};
use agent_framework_sql::{Database, Places, SqlStore, address};
use agent_framework_types::{Error, ErrorKind, Result};

use crate::DuckDbStore;
use crate::connection::{Config, Connection, Open};
use crate::dialect::DuckDb;
use crate::worker::Worker;

const DEFAULT_DATABASE: &str = "agent-framework.duckdb";

/// Makes a [`DuckDbStore`].
#[derive(Default)]
pub struct DuckDbStoreBuilder {
    connection_string: Option<Secret>,
    config: Config,
    opener: Option<Box<Open>>,
    places: Places,
    has_environment: bool,
    database: Option<Arc<dyn Database>>,
}

impl DuckDbStoreBuilder {
    /// The file of the database, `:memory:`, or an address like `md:notes`. Without it the setting `DUCKDB_CONNECTION_STRING` has it, and
    /// without the setting it is the file `agent-framework.duckdb` in the current folder.
    #[must_use]
    pub fn connection_string(mut self, address: impl Into<Secret>) -> Self {
        self.connection_string = Some(address.into());
        self
    }

    /// Sets an option of `DuckDB` for the new connection, for example `threads` or `motherduck_token`.
    #[must_use]
    pub fn config(mut self, name: impl Into<String>, value: impl Into<Secret>) -> Self {
        self.config.insert(name.into(), value.into());
        self
    }

    /// Opens the connection in another way, for example with another driver. The closure gets the address and the options.
    ///
    /// It runs on the thread of the connection at the first operation. After an error it runs again at the next one. The store does not
    /// show its error, because it can quote a password.
    #[must_use]
    pub fn opener(
        mut self,
        open: impl Fn(&Secret, &Config) -> Result<Box<dyn Connection>, Box<dyn StdError + Send + Sync>>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        self.opener = Some(Box::new(open));
        self
    }

    /// A file with a line like `DUCKDB_CONNECTION_STRING=...`. It wins over the environment.
    #[must_use]
    pub fn env_file(mut self, path: impl Into<PathBuf>) -> Self {
        self.places.env_file = Some(path.into());
        self
    }

    /// Other variables than the ones of the process.
    #[must_use]
    pub fn environment(mut self, environment: Environment) -> Self {
        self.places.environment = environment;
        self.has_environment = true;
        self
    }

    /// Uses a database of the program. The store never closes it, and reads no settings.
    #[must_use]
    pub fn database(mut self, database: Arc<dyn Database>) -> Self {
        self.database = Some(database);
        self
    }

    /// Makes the store. It does not connect, and makes no file.
    ///
    /// # Errors
    ///
    /// The address or the name of an option is empty, the `.env` file is not there, a database comes together with other settings, or the
    /// crate has no driver.
    pub fn build(self) -> Result<DuckDbStore> {
        let wrong = |text: &str| Error::new(ErrorKind::InvalidValue, text);
        if let Some(database) = self.database {
            let has_more = self.connection_string.is_some()
                || !self.config.is_empty()
                || self.opener.is_some()
                || self.places.env_file.is_some()
                || self.has_environment;
            if has_more {
                return Err(wrong(
                    "A database cannot be combined with a connection string, options, an opener or places for settings.",
                ));
            }
            return Ok(DuckDbStore(SqlStore::borrowed(DuckDb, database)));
        }
        let settings = self.places.settings("DUCKDB_")?;
        let address = match address(&settings, "connection_string", self.connection_string) {
            Err(error) if error.kind() == ErrorKind::SettingNotFound => DEFAULT_DATABASE.into(),
            address => address?,
        };
        if self.config.contains_key("") {
            return Err(wrong("The name of a DuckDB config option is empty."));
        }
        #[cfg(feature = "driver")]
        let own: Option<Box<Open>> = Some(Box::new(crate::driver::open));
        #[cfg(not(feature = "driver"))]
        let own: Option<Box<Open>> = None;
        let open = self.opener.or(own).ok_or_else(|| {
            Error::new(
                ErrorKind::Unsupported,
                "This build has no DuckDB driver. Turn on the feature `driver` of agent-framework-rust-duckdb, or set an opener.",
            )
        })?;
        let worker = Worker::new(address, self.config, open);
        Ok(DuckDbStore(SqlStore::new(DuckDb, Arc::new(worker))))
    }
}

//! What a program can say about a store before it exists.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::{BoxFuture, Environment, Secret};
use agent_framework_sql::{Database, Places, SqlStore};
use agent_framework_types::{Error, ErrorKind, Result};

use crate::OracleStore;
use crate::connection::{Connection, Open};
use crate::database::{OracleDatabase, Server};
use crate::dialect::Oracle;
use crate::driver;
use crate::login::{AccessToken, Login, TokenSource};

/// The most open connections without another choice, as in Python.
const MAX_CONNECTIONS: usize = 4;
const CONNECT: Duration = Duration::from_secs(20);
const SILENCE: Duration = Duration::from_secs(30);

/// Makes an [`OracleStore`].
///
/// Each part that the program does not set comes from the file of [`env_file`](Self::env_file), and then from the environment, for example
/// `ORACLE_DSN`.
#[derive(Default)]
pub struct OracleStoreBuilder {
    login: Login,
    token: Option<Box<TokenSource>>,
    max_connections: Option<usize>,
    query_timeout: Option<Duration>,
    opener: Option<Box<Open>>,
    places: Places,
    database: Option<Arc<dyn Database>>,
}

impl OracleStoreBuilder {
    /// The address, for example `host:1521/service`. Without it the setting `ORACLE_DSN` has it, or `ORACLE_HOST`, `ORACLE_PORT`,
    /// `ORACLE_SERVICE_NAME` and `ORACLE_PROTOCOL` have its parts.
    #[must_use]
    pub fn dsn(mut self, address: impl Into<Secret>) -> Self {
        self.login.dsn = Some(address.into());
        self
    }

    /// The user, or `ORACLE_USER`. The tables are in the schema of this user.
    #[must_use]
    pub fn user(mut self, name: impl Into<Secret>) -> Self {
        self.login.user = Some(name.into());
        self
    }

    /// The password, or `ORACLE_PASSWORD`.
    #[must_use]
    pub fn password(mut self, password: impl Into<Secret>) -> Self {
        self.login.password = Some(password.into());
        self
    }

    /// Signs in with a token, instead of a name and a password. `ORACLE_ACCESS_TOKEN` can have one that never changes. The
    /// store does not look there when the program gives a password.
    ///
    /// The store asks for a token for each new connection. Keep a token until it is old, so that this is fast.
    #[must_use]
    pub fn access_token(
        mut self,
        source: impl Fn() -> BoxFuture<'static, Result<AccessToken>> + Send + Sync + 'static,
    ) -> Self {
        self.token = Some(Box::new(source));
        self
    }

    /// The folder with the file `ewallet.pem`, or `ORACLE_WALLET_LOCATION`. It has the certificates for a connection with TLS.
    #[must_use]
    pub fn wallet_location(mut self, folder: impl Into<String>) -> Self {
        self.login.wallet_location = Some(folder.into());
        self
    }

    /// The password of the wallet, or `ORACLE_WALLET_PASSWORD`.
    #[must_use]
    pub fn wallet_password(mut self, password: impl Into<Secret>) -> Self {
        self.login.wallet_password = Some(password.into());
        self
    }

    /// The folder with the file `tnsnames.ora`, or `ORACLE_CONFIG_DIR`.
    #[must_use]
    pub fn config_dir(mut self, folder: impl Into<String>) -> Self {
        self.login.config_dir = Some(folder.into());
        self
    }

    /// The most open connections, or `ORACLE_MAX`. The default is 4.
    #[must_use]
    pub fn max_connections(mut self, count: usize) -> Self {
        self.max_connections = Some(count);
        self
    }

    /// The longest silence of the server in one statement. After it the statement is an error. Zero: no limit. The default is 30 seconds.
    #[must_use]
    pub fn query_timeout(mut self, limit: Duration) -> Self {
        self.query_timeout = Some(limit);
        self
    }

    /// Opens the connections in another way, for example with more options of the driver.
    ///
    /// The closure runs on the thread of the new connection, so it can block. Its error goes to the caller, so it must not quote a password.
    ///
    /// ```no_run
    /// use agent_framework_oracle::{OracleError, OracleStore};
    /// use agent_framework_sql::driver_error;
    ///
    /// # fn run() -> agent_framework_types::Result<()> {
    /// let store = OracleStore::builder().opener(|_login| {
    ///     let config = oracledb::Config::default().set_cclass("notes");
    ///     let connection = oracledb::connect(config);
    ///     let connection = connection.map_err(|error| driver_error("Oracle", OracleError::from(error)))?;
    ///     Ok(Box::new(connection))
    /// });
    /// # store.build().map(drop)
    /// # }
    /// ```
    #[must_use]
    pub fn opener(
        mut self,
        open: impl Fn(&Login) -> Result<Box<dyn Connection>> + Send + Sync + 'static,
    ) -> Self {
        self.opener = Some(Box::new(open));
        self
    }

    /// A file with lines like `ORACLE_DSN=...`. It wins over the environment.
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
    /// A part of the address or of the sign-in is empty, a setting has a mistake, or the `.env` file is not there.
    pub fn build(self) -> Result<OracleStore> {
        if let Some(database) = self.database {
            return Ok(OracleStore(SqlStore::borrowed(Oracle, database)));
        }
        let settings = self.places.settings("ORACLE_")?;
        let limit = self.query_timeout.unwrap_or(SILENCE);
        let login = Login {
            connect_timeout: CONNECT,
            query_timeout: Some(limit).filter(|limit| !limit.is_zero()),
            ..self.login
        };
        // A token of the environment must not win over the sign-in that the program chose.
        let has_password = login.password.is_some();
        let mut login = login.complete(&settings)?;
        if self.token.is_none() && !has_password {
            let token = settings.get::<Secret>("access_token", None)?;
            login.access_token = token.map(AccessToken::new);
        }
        let most = settings.get("max", self.max_connections)?;
        let most = most.unwrap_or(MAX_CONNECTIONS);
        if most == 0 {
            let text = "max must be 1 or more connections.";
            return Err(Error::new(ErrorKind::InvalidValue, text));
        }
        let open = self.opener.unwrap_or_else(|| Box::new(driver::open));
        let server = Server::new(login, self.token, open);
        let database = OracleDatabase::new(server, most);
        Ok(OracleStore(SqlStore::new(Oracle, Arc::new(database))))
    }
}

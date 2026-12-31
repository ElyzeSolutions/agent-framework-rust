//! Opens connections.

use std::time::Duration;

use agent_framework_core::{BoxFuture, Secret};
use agent_framework_sql::Connector;
use agent_framework_types::{Error, ErrorKind, Result};
use tiberius::{AuthMethod, Client, Config, SqlBrowser};
use tokio::net::TcpStream;
use tokio::time::timeout;
use tokio_util::compat::{Compat, TokioAsyncWriteCompatExt};

use super::error::failed;

/// Gives a token for a new connection.
pub(crate) type TokenSource =
    Box<dyn Fn() -> BoxFuture<'static, Result<Secret>> + Send + Sync + 'static>;

pub(super) type Connection = Client<Compat<TcpStream>>;

/// The longest wait for a new connection.
const CONNECT: Duration = Duration::from_secs(15);
/// The longest wait for the answer of an open connection that nobody used for a while.
const PING: Duration = Duration::from_secs(5);
/// A connection that was in use this short time ago is open.
const FRESH: Duration = Duration::from_secs(30);

/// The address of a server.
pub(super) struct Server {
    config: Config,
    token: Option<TokenSource>,
}

impl Server {
    pub(super) fn new(
        address: &Secret,
        token: Option<TokenSource>,
        query_timeout: Option<Duration>,
    ) -> Result<Self> {
        check_sign_in(address.expose())?;
        // The error of the driver can quote the address, and with it the password.
        let mut config = Config::from_ado_string(address.expose()).map_err(|_| {
            Error::new(
                ErrorKind::InvalidValue,
                "connection_string is no valid SQL Server address. Put a value with ';' or quotes into double quotes.",
            )
        })?;
        config.handshake_timeout(Some(CONNECT));
        if let Some(limit) = query_timeout {
            config.command_timeout((!limit.is_zero()).then_some(limit));
        }
        Ok(Self { config, token })
    }

    async fn open(&self) -> Result<Connection> {
        let mut config = self.config.clone();
        if let Some(source) = &self.token {
            let token = source().await?;
            config.authentication(AuthMethod::aad_token(token.expose()));
        }
        match connect(config.clone()).await {
            // Azure SQL sends a client from its gateway to the server of the database.
            Err(tiberius::error::Error::Routing { host, port }) => {
                config.host(host);
                config.port(port);
                connect(config).await.map_err(failed)
            }
            result => result.map_err(failed),
        }
    }
}

/// The driver does not know these ways to sign in, and would try an empty name.
fn check_sign_in(address: &str) -> Result<()> {
    for part in address.split(';') {
        let (name, value) = part.split_once('=').unwrap_or((part, ""));
        let name = name.trim().to_ascii_lowercase();
        let is_off = matches!(
            value.trim().to_ascii_lowercase().as_str(),
            "" | "false" | "no"
        );
        let is_unknown = matches!(
            name.as_str(),
            "authentication" | "trusted_connection" | "integrated security" | "integratedsecurity"
        );
        if is_unknown && !is_off && !value.trim().eq_ignore_ascii_case("SqlPassword") {
            return Err(Error::new(
                ErrorKind::Unsupported,
                format!(
                    "connection_string cannot use '{name}'. Sign in with a name and a password, or with the token of the builder."
                ),
            ));
        }
    }
    Ok(())
}

async fn connect(config: Config) -> tiberius::Result<Connection> {
    let stream = TcpStream::connect_named(&config).await?;
    // The driver keeps its buffers in this future.
    Box::pin(Client::connect(config, stream.compat_write())).await
}

impl Connector for Server {
    type Connection = Connection;

    fn connect(&self) -> BoxFuture<'_, Result<Connection>> {
        Box::pin(async move {
            // The limit of the driver starts only when the server took the connection.
            timeout(CONNECT * 2, self.open()).await.map_err(|error| {
                let text = "SQL Server gave no connection in 30 seconds.";
                Error::new(ErrorKind::TimedOut, text).with_source(error)
            })?
        })
    }

    /// The driver sees a closed connection only when it uses it.
    fn is_alive<'a>(
        &'a self,
        connection: &'a mut Connection,
        idle: Duration,
    ) -> BoxFuture<'a, bool> {
        Box::pin(async move {
            if idle < FRESH {
                return true;
            }
            let ping = async {
                connection
                    .simple_query("SELECT 1")
                    .await?
                    .into_results()
                    .await
            };
            matches!(timeout(PING, ping).await, Ok(Ok(_)))
        })
    }
}

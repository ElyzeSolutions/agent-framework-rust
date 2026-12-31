//! Opens connections.

use std::str::FromStr;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use agent_framework_core::telemetry::log_text;
use agent_framework_core::{BoxFuture, Secret};
use agent_framework_sql::{Connector, driver_error};
use agent_framework_types::{Error, ErrorKind, Result};
use rustls::ClientConfig;
use rustls::crypto::aws_lc_rs;
use rustls_platform_verifier::BuilderVerifierExt;
use tokio_postgres::{Client, Config};
use tokio_postgres_rustls::MakeRustlsConnect;

use super::error::failed;

/// The address of a server.
pub(super) struct Server {
    config: Config,
    tls: OnceLock<ClientConfig>,
}

impl Server {
    pub(super) fn new(address: &Secret, tls: Option<ClientConfig>) -> Result<Self> {
        // The error of the driver can quote the address, and with it the password.
        let config = Config::from_str(address.expose()).map_err(|_| {
            Error::new(
                ErrorKind::InvalidValue,
                "connection_string is no valid PostgreSQL address.",
            )
        })?;
        Ok(Self {
            config,
            tls: tls.map_or_else(OnceLock::new, OnceLock::from),
        })
    }

    /// The certificates of the operating system can be many files, so they are read once and only for a connection.
    fn tls(&self) -> Result<ClientConfig> {
        if let Some(config) = self.tls.get() {
            return Ok(config.clone());
        }
        let provider = Arc::new(aws_lc_rs::default_provider());
        let config = ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .and_then(BuilderVerifierExt::with_platform_verifier)
            .map_err(|error| driver_error("PostgreSQL", error))?
            .with_no_client_auth();
        Ok(self.tls.get_or_init(|| config).clone())
    }
}

impl Connector for Server {
    type Connection = Client;

    fn connect(&self) -> BoxFuture<'_, Result<Client>> {
        Box::pin(async move {
            let tls = MakeRustlsConnect::new(self.tls()?);
            let (client, connection) = self.config.connect(tls).await.map_err(failed)?;
            // It ends when the client is dropped.
            tokio::spawn(async move {
                if let Err(error) = connection.await {
                    tracing::warn!(error = %log_text(&failed(error)), "A connection to PostgreSQL broke.");
                }
            });
            Ok(client)
        })
    }

    fn is_alive<'a>(&'a self, client: &'a mut Client, _: Duration) -> BoxFuture<'a, bool> {
        Box::pin(async move { !client.is_closed() })
    }
}

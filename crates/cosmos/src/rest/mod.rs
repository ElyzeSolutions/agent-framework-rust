//! A small client for the REST API of Azure Cosmos DB.

mod connection;
mod container;
mod create;
mod merge;
mod path;
mod patience;
mod session;
mod sign;

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_transport::{HttpTransport, Transport};
use http::HeaderValue;

pub use agent_framework_transport::TokenCredential;
pub use sign::{AccountKey, COSMOS_SCOPE, Credential, SignedTransport};

use crate::{Container, ContainerSpec, CosmosClient, CosmosError};
use connection::Connection;
use container::RestContainer;

/// Talks to one account over its REST API.
///
/// It knows what the stores of this crate need: queries, batches in one partition, and the life of databases and containers. It
/// waits and tries again when the service is busy. After an unclear answer it repeats only reads.
#[derive(Clone)]
pub struct RestClient(Arc<Connection>);

impl RestClient {
    /// Connects to an account, for example `https://<account>.documents.azure.com:443/`. It sends nothing yet.
    ///
    /// # Errors
    ///
    /// The address is not a URL, or the TLS library does not start.
    pub fn connect(endpoint: &str, credential: Credential) -> Result<Self, Error> {
        let transport = HttpTransport::new(endpoint).map_err(|error| {
            let text = "The address of the Azure Cosmos DB account is not possible.";
            Error::new(ErrorKind::InvalidValue, text).with_source(error)
        })?;
        Ok(Self::over(SignedTransport::new(transport, credential)))
    }

    /// Uses a transport of the program. The transport must sign the requests, see [`SignedTransport`].
    pub fn over(transport: impl Transport + 'static) -> Self {
        let user_agent = HeaderValue::from_static(crate::PRODUCT);
        Self(Arc::new(Connection::new(Box::new(transport), user_agent)))
    }

    fn change(self, change: impl FnOnce(&mut Connection)) -> Self {
        match Arc::try_unwrap(self.0) {
            Ok(mut connection) => {
                change(&mut connection);
                Self(Arc::new(connection))
            }
            // Somebody uses the client already. Its settings stay.
            Err(shared) => Self(shared),
        }
    }

    /// Says to the service which program sends the requests. Call it before you give the client away.
    #[must_use]
    pub fn with_user_agent(self, user_agent: HeaderValue) -> Self {
        self.change(|connection| connection.user_agent = user_agent)
    }

    /// The longest time for one try. The default is 60 seconds. Call it before you give the client away.
    #[must_use]
    pub fn with_time_limit(self, limit: Duration) -> Self {
        self.change(|connection| connection.time_limit = limit)
    }
}

impl fmt::Debug for RestClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RestClient")
            .field("address", &self.0.transport.server_address())
            .finish_non_exhaustive()
    }
}

impl CosmosClient for RestClient {
    fn container(&self, database: &str, name: &str) -> Result<Arc<dyn Container>, CosmosError> {
        let path = format!(
            "dbs/{}/colls/{}",
            path::name("database", database)?,
            path::name("container", name)?
        );
        Ok(Arc::new(RestContainer::new(Arc::clone(&self.0), path)))
    }

    fn create_database<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<(), CosmosError>> {
        Box::pin(create::database(&self.0, name))
    }

    fn create_container<'a>(
        &'a self,
        database: &'a str,
        spec: &'a ContainerSpec,
    ) -> BoxFuture<'a, Result<Arc<dyn Container>, CosmosError>> {
        Box::pin(async move {
            create::container(&self.0, database, spec).await?;
            self.container(database, &spec.name)
        })
    }

    fn check_database<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<(), CosmosError>> {
        Box::pin(async move {
            let path = format!("dbs/{}", path::name("database", name)?);
            create::read(&self.0, &path).await.map(drop)
        })
    }

    fn containers<'a>(
        &'a self,
        database: &'a str,
    ) -> BoxFuture<'a, Result<Vec<String>, CosmosError>> {
        Box::pin(create::containers(&self.0, database))
    }

    fn delete_container<'a>(
        &'a self,
        database: &'a str,
        name: &'a str,
    ) -> BoxFuture<'a, Result<(), CosmosError>> {
        Box::pin(create::delete_container(&self.0, database, name))
    }

    fn close(&self) -> BoxFuture<'_, ()> {
        self.0.close();
        Box::pin(std::future::ready(()))
    }
}

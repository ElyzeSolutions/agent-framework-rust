//! How a store reaches its container.

use std::sync::Arc;

use agent_framework_core::types::Result;
use agent_framework_transport::Transport;
use tokio::sync::OnceCell;

use crate::Environment;
use crate::environment::require;
use crate::{Container, ContainerSpec, CosmosClient, Credential, RestClient, SignedTransport};

/// Where the settings of the connection come from.
pub(crate) struct Connection {
    pub(crate) endpoint: Option<String>,
    pub(crate) database: Option<String>,
    pub(crate) container: Option<String>,
    pub(crate) credential: Option<Credential>,
    pub(crate) transport: Option<Arc<dyn Transport>>,
    pub(crate) client: Option<Arc<dyn CosmosClient>>,
    pub(crate) owns_client: bool,
    pub(crate) environment: Environment,
    pub(crate) create_container: bool,
    /// Creates the database too, before the container.
    pub(crate) create_database: bool,
}

/// The container, or what is necessary to create it.
pub(crate) enum Place {
    Ready(Arc<dyn Container>),
    ToCreate {
        client: Arc<dyn CosmosClient>,
        spec: Box<ContainerSpec>,
        with_database: bool,
        /// Empty until the creation worked. So a failure is not kept, and two first uses create it one time.
        container: OnceCell<Arc<dyn Container>>,
    },
}

/// A connection with checked settings.
pub(crate) struct Connected {
    pub(crate) database: String,
    pub(crate) container: String,
    pub(crate) place: Place,
    /// The client, when the store must close it.
    pub(crate) owned: Option<Arc<dyn CosmosClient>>,
}

impl Connected {
    /// The program knows the names, not the store.
    pub(crate) fn in_container(container: Arc<dyn Container>) -> Self {
        Self {
            database: String::new(),
            container: String::new(),
            place: Place::Ready(container),
            owned: None,
        }
    }

    pub(crate) async fn open(&self) -> Result<Arc<dyn Container>> {
        match &self.place {
            Place::Ready(container) => Ok(Arc::clone(container)),
            Place::ToCreate {
                client,
                spec,
                with_database,
                container,
            } => {
                let create = || async {
                    if *with_database {
                        client.create_database(&self.database).await?;
                    }
                    client.create_container(&self.database, spec).await
                };
                Ok(Arc::clone(container.get_or_try_init(create).await?))
            }
        }
    }
}

impl Default for Connection {
    fn default() -> Self {
        Self {
            endpoint: None,
            database: None,
            container: None,
            credential: None,
            transport: None,
            client: None,
            owns_client: false,
            environment: Environment::process(),
            create_container: true,
            create_database: false,
        }
    }
}

impl Connection {
    pub(crate) fn connect(self, key_paths: &[&str], ttl: Option<i64>) -> Result<Connected> {
        let environment = self.environment;
        let name = "AZURE_COSMOS_DATABASE_NAME";
        let database = require(&environment, "database_name", self.database, &[name])?;
        let name = "AZURE_COSMOS_CONTAINER_NAME";
        let container = require(&environment, "container_name", self.container, &[name])?;
        let is_own = self.client.is_none() || self.owns_client;
        let client = if let Some(client) = self.client {
            client
        } else {
            let name = "AZURE_COSMOS_ENDPOINT";
            let endpoint = require(&environment, "endpoint", self.endpoint, &[name])?;
            let credential = if let Some(credential) = self.credential {
                credential
            } else {
                Credential::key(&require(&environment, "key", None, &["AZURE_COSMOS_KEY"])?)?
            };
            let client = match self.transport {
                Some(transport) => RestClient::over(SignedTransport::new(transport, credential)),
                None => RestClient::connect(&endpoint, credential)?,
            };
            Arc::new(client)
        };
        // It sends nothing, but it finds a name that is not possible.
        let handle = client.container(&database, &container)?;
        let place = if self.create_container {
            let mut spec = ContainerSpec::new(&container, key_paths);
            spec.default_ttl = ttl;
            Place::ToCreate {
                client: Arc::clone(&client),
                spec: Box::new(spec),
                with_database: self.create_database,
                container: OnceCell::new(),
            }
        } else {
            Place::Ready(handle)
        };
        Ok(Connected {
            database,
            container,
            place,
            owned: is_own.then_some(client),
        })
    }
}

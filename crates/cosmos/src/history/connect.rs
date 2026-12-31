//! How a history reaches its container.

use std::sync::Arc;

use agent_framework_core::types::Result;
use agent_framework_transport::Transport;
use tokio::sync::OnceCell;

use crate::Environment;
use crate::environment::require;
use crate::{Container, ContainerSpec, CosmosClient, Credential, RestClient, SignedTransport};

/// Where the settings of the connection come from.
pub(super) struct Connection {
    pub(super) endpoint: Option<String>,
    pub(super) database: Option<String>,
    pub(super) container: Option<String>,
    pub(super) credential: Option<Credential>,
    pub(super) transport: Option<Arc<dyn Transport>>,
    pub(super) client: Option<Arc<dyn CosmosClient>>,
    pub(super) owns_client: bool,
    pub(super) environment: Environment,
    pub(super) create_container: bool,
}

/// The container, or what is necessary to create it.
pub(super) enum Place {
    Ready(Arc<dyn Container>),
    ToCreate {
        client: Arc<dyn CosmosClient>,
        spec: Box<ContainerSpec>,
        /// Empty until the creation worked. So a failure is not kept, and two first uses create it one time.
        container: OnceCell<Arc<dyn Container>>,
    },
}

/// A connection with checked settings.
pub(super) struct Connected {
    pub(super) database: String,
    pub(super) container: String,
    pub(super) place: Place,
    /// The client, when the history must close it.
    pub(super) owned: Option<Arc<dyn CosmosClient>>,
}

impl Connected {
    /// The program knows the names, not the history.
    pub(super) fn in_container(container: Arc<dyn Container>) -> Self {
        Self {
            database: String::new(),
            container: String::new(),
            place: Place::Ready(container),
            owned: None,
        }
    }

    pub(super) async fn open(&self) -> Result<Arc<dyn Container>> {
        match &self.place {
            Place::Ready(container) => Ok(Arc::clone(container)),
            Place::ToCreate {
                client,
                spec,
                container,
            } => {
                let create = || client.create_container(&self.database, spec);
                Ok(Arc::clone(container.get_or_try_init(create).await?))
            }
        }
    }
}

impl Connection {
    pub(super) fn connect(self, key_paths: &[&str], ttl: Option<i64>) -> Result<Connected> {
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

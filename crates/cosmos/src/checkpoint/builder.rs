//! The settings of a checkpoint storage.

use std::fmt;
use std::sync::Arc;

use agent_framework_core::types::Result;
use agent_framework_transport::Transport;
use tokio::sync::OnceCell;

use super::{CosmosCheckpointStorage, Shared};
use crate::connect::{Connected, Connection};
use crate::{Container, CosmosClient, Credential, DataOwner, Environment};

/// Collects the settings of a [`CosmosCheckpointStorage`].
///
/// There are three ways to connect:
///
/// 1. [`in_container`](Self::in_container): no other setting is necessary.
/// 2. [`client`](Self::client): the names of the database and the container are necessary.
/// 3. None of them: also the address and a credential are necessary.
///
/// A missing setting comes from the environment: `AZURE_COSMOS_ENDPOINT`, `AZURE_COSMOS_DATABASE_NAME`,
/// `AZURE_COSMOS_CONTAINER_NAME` and `AZURE_COSMOS_KEY`.
#[must_use]
pub struct CosmosCheckpointStorageBuilder {
    connection: Connection,
    in_container: Option<Arc<dyn Container>>,
    owner: Option<DataOwner>,
}

impl Default for CosmosCheckpointStorageBuilder {
    fn default() -> Self {
        Self {
            connection: Connection {
                create_database: true,
                ..Connection::default()
            },
            in_container: None,
            owner: None,
        }
    }
}

impl CosmosCheckpointStorageBuilder {
    /// The address of the account.
    pub fn endpoint(mut self, endpoint: impl Into<String>) -> Self {
        self.connection.endpoint = Some(endpoint.into());
        self
    }

    /// The database. The first use creates it when it does not exist.
    pub fn database(mut self, name: impl Into<String>) -> Self {
        self.connection.database = Some(name.into());
        self
    }

    /// The container. The first use creates it when it does not exist.
    pub fn container(mut self, name: impl Into<String>) -> Self {
        self.connection.container = Some(name.into());
        self
    }

    /// Who sends the requests.
    pub fn credential(mut self, credential: Credential) -> Self {
        self.connection.credential = Some(credential);
        self
    }

    /// Sends through this transport instead of the ready one. The storage signs the requests before it.
    pub fn transport(mut self, transport: Arc<dyn Transport>) -> Self {
        self.connection.transport = Some(transport);
        self
    }

    /// Uses a client of the program. The storage does not close it.
    pub fn client(mut self, client: Arc<dyn CosmosClient>) -> Self {
        self.connection.client = Some(client);
        self
    }

    /// Lets the storage close the client of the program too.
    pub fn owns_client(mut self, owns: bool) -> Self {
        self.connection.owns_client = owns;
        self
    }

    /// Uses a container of the program. The storage does not create it. Its partition key must be `/workflow_name`, or `/tenant_id`,
    /// `/user_id` and `/workflow_name` with an [`owner`](Self::owner).
    pub fn in_container(mut self, container: Arc<dyn Container>) -> Self {
        self.in_container = Some(container);
        self
    }

    /// Reads missing settings from here instead of the process.
    pub fn environment(mut self, environment: Environment) -> Self {
        self.connection.environment = environment;
        self
    }

    /// `false`: never create the database or the container, and do not ask if they exist. For an identity that has rights on data only.
    pub fn create_container(mut self, create: bool) -> Self {
        self.connection.create_container = create;
        self
    }

    /// Whose checkpoints the storage reads and writes. It sees no others. For the next person, take
    /// [`for_owner`](CosmosCheckpointStorage::for_owner) of the ready storage: it uses the same connection.
    pub fn owner(mut self, owner: DataOwner) -> Self {
        self.owner = Some(owner);
        self
    }

    /// Checks the settings. It sends nothing.
    ///
    /// # Errors
    ///
    /// A setting is missing or has a value that is not possible.
    pub fn build(self) -> Result<CosmosCheckpointStorage> {
        if let Some(owner) = &self.owner {
            owner.check()?;
        }
        let paths: &[&str] = match self.owner {
            Some(_) => &["/tenant_id", "/user_id", "/workflow_name"],
            None => &["/workflow_name"],
        };
        let connected = match self.in_container {
            Some(container) => Connected::in_container(container),
            None => self.connection.connect(paths, None)?,
        };
        Ok(CosmosCheckpointStorage {
            shared: Arc::new(Shared {
                connected,
                is_closed: false.into(),
                ended: OnceCell::new(),
            }),
            owner: self.owner,
        })
    }
}

impl fmt::Debug for CosmosCheckpointStorageBuilder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CosmosCheckpointStorageBuilder")
            .field("database", &self.connection.database)
            .field("container", &self.connection.container)
            .field("credential", &self.connection.credential)
            .field("owner", &self.owner)
            .finish_non_exhaustive()
    }
}

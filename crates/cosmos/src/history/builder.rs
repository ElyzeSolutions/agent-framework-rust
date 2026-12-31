//! The settings of a history.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{Clock, Session, SystemClock};
use agent_framework_transport::Transport;

use super::connect::{Connected, Connection};
use super::{CosmosHistory, limits};
use crate::environment::Environment;
use crate::{Container, CosmosClient, Credential};

/// Whose conversation it is.
///
/// With an owner the partition key has three levels: tenant, user, session. So a session id of another person finds nothing, also
/// when somebody guesses it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Owner {
    /// The tenant.
    pub tenant_id: String,
    /// The person in the tenant.
    pub user_id: String,
}

pub(super) type OwnerOf = Arc<dyn Fn(&Session) -> Result<Owner> + Send + Sync>;

/// Collects the settings of a [`CosmosHistory`].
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
pub struct CosmosHistoryBuilder {
    source_id: String,
    connection: Connection,
    in_container: Option<Arc<dyn Container>>,
    owner: Option<OwnerOf>,
    max_messages: Option<usize>,
    message_ttl: Option<Duration>,
    max_batch_size: usize,
    page_size: Option<u32>,
    clock: Arc<dyn Clock>,
}

impl Default for CosmosHistoryBuilder {
    fn default() -> Self {
        Self {
            source_id: "azure_cosmos_history".into(),
            connection: Connection {
                endpoint: None,
                database: None,
                container: None,
                credential: None,
                transport: None,
                client: None,
                owns_client: false,
                environment: Environment::process(),
                create_container: true,
            },
            in_container: None,
            owner: None,
            max_messages: None,
            message_ttl: None,
            max_batch_size: limits::OPERATIONS,
            page_size: None,
            clock: Arc::new(SystemClock),
        }
    }
}

impl CosmosHistoryBuilder {
    /// The name of the store in an agent. It is in each document: two stores with different names can share a container and do not
    /// see each other's messages. The default is `azure_cosmos_history`.
    pub fn source_id(mut self, id: impl Into<String>) -> Self {
        self.source_id = id.into();
        self
    }

    /// The address of the account.
    pub fn endpoint(mut self, endpoint: impl Into<String>) -> Self {
        self.connection.endpoint = Some(endpoint.into());
        self
    }

    /// The database. It must exist: the store never creates one.
    pub fn database(mut self, name: impl Into<String>) -> Self {
        self.connection.database = Some(name.into());
        self
    }

    /// The container.
    pub fn container(mut self, name: impl Into<String>) -> Self {
        self.connection.container = Some(name.into());
        self
    }

    /// Who sends the requests.
    pub fn credential(mut self, credential: Credential) -> Self {
        self.connection.credential = Some(credential);
        self
    }

    /// Sends through this transport instead of the ready one. The store signs the requests before it.
    pub fn transport(mut self, transport: Arc<dyn Transport>) -> Self {
        self.connection.transport = Some(transport);
        self
    }

    /// Uses a client of the program. The store does not close it.
    pub fn client(mut self, client: Arc<dyn CosmosClient>) -> Self {
        self.connection.client = Some(client);
        self
    }

    /// Lets the store close the client of the program too.
    pub fn owns_client(mut self, owns: bool) -> Self {
        self.connection.owns_client = owns;
        self
    }

    /// Uses a container of the program. The store does not create it.
    pub fn in_container(mut self, container: Arc<dyn Container>) -> Self {
        self.in_container = Some(container);
        self
    }

    /// Reads missing settings from here instead of the process.
    pub fn environment(mut self, environment: Environment) -> Self {
        self.connection.environment = environment;
        self
    }

    /// `false`: never create the container, and do not ask if it exists. For an identity that has rights on data only.
    pub fn create_container(mut self, create: bool) -> Self {
        self.connection.create_container = create;
        self
    }

    /// Says who owns a session. The owner becomes a part of the partition key and of each document. An error stops the operation.
    pub fn owner(
        mut self,
        owner: impl Fn(&Session) -> Result<Owner> + Send + Sync + 'static,
    ) -> Self {
        self.owner = Some(Arc::new(owner));
        self
    }

    /// Loads only the newest messages. The store keeps all of them.
    pub fn max_messages(mut self, count: usize) -> Self {
        self.max_messages = Some(count);
        self
    }

    /// The service removes each message after this time. Without it a message stays, or follows the setting of the container.
    pub fn message_ttl(mut self, time: Duration) -> Self {
        self.message_ttl = Some(time);
        self
    }

    /// Writes at most so many messages in one step, from 1 to 100. The messages of one step are stored together or not at all.
    pub fn max_batch_size(mut self, count: usize) -> Self {
        self.max_batch_size = count;
        self
    }

    /// Reads so many documents in one answer of the service. Without it the service decides.
    pub fn page_size(mut self, count: u32) -> Self {
        self.page_size = Some(count);
        self
    }

    /// Takes the time from this clock.
    pub fn clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.clock = clock;
        self
    }

    /// Checks the settings. It sends nothing.
    ///
    /// # Errors
    ///
    /// A setting is missing or has a value that is not possible.
    pub fn build(self) -> Result<CosmosHistory> {
        let invalid = |text: &str| Err(Error::new(ErrorKind::InvalidValue, text));
        if !(1..=limits::OPERATIONS).contains(&self.max_batch_size) {
            return invalid("max_batch_size must be between 1 and 100");
        }
        if self.max_messages == Some(0) {
            return invalid("max_messages must be greater than 0");
        }
        let ttl = self.message_ttl.map(|time| time.as_secs());
        if ttl == Some(0) {
            return invalid("message_ttl must be at least one second");
        }
        let paths: &[&str] = match self.owner {
            Some(_) => &["/tenant_id", "/user_id", "/session_id"],
            None => &["/session_id"],
        };
        let connected = match self.in_container {
            Some(container) => Connected::in_container(container),
            None => self.connection.connect(paths, ttl.map(|_| -1))?,
        };
        Ok(CosmosHistory {
            source_id: self.source_id,
            connected,
            is_closed: false.into(),
            owner: self.owner,
            max_messages: self.max_messages,
            ttl,
            max_batch_size: self.max_batch_size,
            page_size: self.page_size,
            clock: self.clock,
        })
    }
}

impl fmt::Debug for CosmosHistoryBuilder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CosmosHistoryBuilder")
            .field("source_id", &self.source_id)
            .field("database", &self.connection.database)
            .field("container", &self.connection.container)
            .field("credential", &self.connection.credential)
            .finish_non_exhaustive()
    }
}

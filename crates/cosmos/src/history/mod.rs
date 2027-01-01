//! The messages of conversations in Azure Cosmos DB.

mod builder;
mod document;
mod read;
mod save;

use std::collections::BTreeSet;
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use agent_framework_core::telemetry::{features, mark_feature_used};
use agent_framework_core::types::{Error, ErrorKind, Message, Result};
use agent_framework_core::{BoxFuture, Clock, HistoryStore, Session};
use serde_json::Value;
use tokio::sync::OnceCell;

pub use builder::CosmosHistoryBuilder;

use crate::connect::Connected;
use crate::limits::pause;
use crate::{Container, CosmosErrorKind, DataOwner, Operation, Query, Scope};
use builder::OwnerOf;
use document::Target;

/// So often an operation starts again because somebody else changed the conversation, or because an answer was not clear.
const MOST_TRIES: u32 = 10;

/// Keeps the messages of conversations in Azure Cosmos DB.
///
/// Each message is one document, and each session is one partition. The documents are the ones of the Python version: both can work
/// on the same container.
///
/// - The container is created at the first use. The database is not.
/// - `save` skips messages that are stored already. It never stores a message two times when it sends a request again.
/// - Two savers of one session do not mix or overwrite their messages: the second one sees that the conversation has changed, reads
///   it again and writes behind it.
/// - More than 100 messages need several steps. When a later step fails, the messages before it stay, and the next `save` of the same
///   messages writes the rest.
pub struct CosmosHistory {
    source_id: String,
    connected: Connected,
    is_closed: AtomicBool,
    /// The client closed to the end.
    ended: OnceCell<()>,
    owner: Option<OwnerOf>,
    max_messages: Option<usize>,
    ttl: Option<u64>,
    max_batch_size: usize,
    page_size: Option<u32>,
    clock: Arc<dyn Clock>,
}

impl CosmosHistory {
    /// Starts with the default settings.
    pub fn builder() -> CosmosHistoryBuilder {
        CosmosHistoryBuilder::default()
    }

    /// The name of the database. It is empty when the program gave the container.
    #[must_use]
    pub fn database_name(&self) -> &str {
        &self.connected.database
    }

    /// The name of the container. It is empty when the program gave the container.
    #[must_use]
    pub fn container_name(&self) -> &str {
        &self.connected.container
    }

    /// The largest number of messages that one step writes.
    #[must_use]
    pub fn max_batch_size(&self) -> usize {
        self.max_batch_size
    }

    /// Whose documents an operation may touch.
    fn target(&self, session: &Session) -> Result<Target> {
        let owner = self
            .owner
            .as_ref()
            .map(|owner| owner(session))
            .transpose()?;
        if let Some(owner) = &owner {
            owner.check()?;
        }
        Ok(Target {
            source_id: self.source_id.clone(),
            session_id: session.id().to_owned(),
            owner,
            page_size: self.page_size,
        })
    }

    async fn open(&self) -> Result<Arc<dyn Container>> {
        if self.is_closed.load(Ordering::Acquire) {
            let text = "The history in Azure Cosmos DB is closed.";
            return Err(Error::new(ErrorKind::Storage, text));
        }
        self.connected.open().await
    }

    /// The number of stored messages of a session.
    ///
    /// # Errors
    ///
    /// The service did not answer the query.
    pub async fn count(&self, session: &Session) -> Result<u64> {
        let target = self.target(session)?;
        let query = target.query("VALUE COUNT(1)", "");
        let counts = self.open().await?.query(&query).await?;
        Ok(counts.iter().filter_map(Value::as_u64).sum())
    }

    /// Removes the messages of a session and returns their number. Messages of other stores stay.
    ///
    /// # Errors
    ///
    /// The service did not answer. A part of the messages can be gone already.
    pub async fn clear(&self, session: &Session) -> Result<u64> {
        let target = self.target(session)?;
        let container = self.open().await?;
        let partition = target.partition();
        let query = target.query("c.id", "");
        let mut gone = BTreeSet::new();
        let mut tries = 0;
        'all: loop {
            let found = container.query(&query).await?;
            let id = |found: &Value| Some(found.get("id")?.as_str()?.to_owned());
            let ids: Vec<_> = found
                .iter()
                .filter_map(id)
                .filter(|id| !id.is_empty())
                .collect();
            gone.extend(ids.iter().cloned());
            for some in ids.chunks(self.max_batch_size) {
                let delete = |id: &String| Operation::Delete { id: id.clone() };
                let operations: Vec<_> = some.iter().map(delete).collect();
                let Err(error) = container.batch(&partition, &operations).await else {
                    continue;
                };
                // Somebody else removed one of them, or the answer is lost. What is left?
                let is_repeatable = match error.kind() {
                    CosmosErrorKind::NotFound => error.operation().is_some(),
                    kind => kind == CosmosErrorKind::Unclear,
                };
                tries += 1;
                if !is_repeatable || tries >= MOST_TRIES {
                    return Err(error.into());
                }
                pause(tries).await;
                continue 'all;
            }
            session.remove(&self.pending_key());
            return Ok(gone.len() as u64);
        }
    }

    /// The ids of all sessions that have messages of this store, in order. It reads the whole container, and it does not look at owners:
    /// use it for administration only.
    ///
    /// # Errors
    ///
    /// The service did not answer the query.
    pub async fn sessions(&self) -> Result<Vec<String>> {
        self.sessions_where("", |query| query).await
    }

    /// The ids of the sessions of one owner, in order.
    ///
    /// # Errors
    ///
    /// The owner is not possible, or the service did not answer the query.
    pub async fn sessions_of(&self, owner: &DataOwner) -> Result<Vec<String>> {
        owner.check()?;
        self.sessions_where(DataOwner::FILTER, |query| owner.add_to(query))
            .await
    }

    async fn sessions_where(
        &self,
        filter: &str,
        add: impl FnOnce(Query) -> Query + Send,
    ) -> Result<Vec<String>> {
        let text = format!(
            "SELECT DISTINCT VALUE c.session_id FROM c WHERE c.source_id = @source_id{filter}"
        );
        let query = Query::new(text, Scope::All).with("@source_id", self.source_id.as_str());
        let query = add(query);
        let found = self.open().await?.query(&query).await?;
        let ids: BTreeSet<_> = found.iter().filter_map(Value::as_str).collect();
        Ok(ids.into_iter().map(Into::into).collect())
    }

    /// Ends the work. Later operations fail. It closes only a client that the store made itself.
    pub async fn close(&self) {
        self.is_closed.store(true, Ordering::Release);
        if let Some(client) = &self.connected.owned {
            // A close that the caller drops does not count: the next one closes again.
            self.ended.get_or_init(|| client.close()).await;
        }
    }
}

impl HistoryStore for CosmosHistory {
    fn id(&self) -> &str {
        &self.source_id
    }

    fn load<'a>(&'a self, session: &'a Session) -> BoxFuture<'a, Result<Vec<Message>>> {
        mark_feature_used(features::AZURE_COSMOS);
        Box::pin(self.read_messages(session))
    }

    fn save<'a>(
        &'a self,
        session: &'a Session,
        messages: &'a [Message],
    ) -> BoxFuture<'a, Result<()>> {
        mark_feature_used(features::AZURE_COSMOS);
        Box::pin(self.write_messages(session, messages))
    }
}

impl fmt::Debug for CosmosHistory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CosmosHistory")
            .field("source_id", &self.source_id)
            .field("database", &self.connected.database)
            .field("container", &self.connected.container)
            .finish_non_exhaustive()
    }
}

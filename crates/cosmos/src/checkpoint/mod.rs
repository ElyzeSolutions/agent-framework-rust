//! Checkpoints of workflows in Azure Cosmos DB.

mod builder;
mod document;

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use agent_framework_core::BoxFuture;
use agent_framework_core::telemetry::{features, mark_feature_used};
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_workflows::{CheckpointStorage, WorkflowCheckpoint, latest_checkpoint};
use serde_json::Value;
use tokio::sync::OnceCell;

pub use builder::CosmosCheckpointStorageBuilder;

use crate::connect::Connected;
use crate::limits::pause;
use crate::{Container, CosmosErrorKind, DataOwner, Operation, PartitionKey, Query, Scope};
use document::failed;

/// So many of the newest checkpoints are read first. Nearly always the newest one is alone at its time.
const FIRST_LOOK: usize = 10;
/// So often a write starts again when its answer is lost.
const MOST_TRIES: u32 = 6;

/// Keeps the checkpoints of workflows in Azure Cosmos DB.
///
/// Each checkpoint is one document of at most 2 MB, and each workflow is one partition. The database and the container are created at
/// the first use.
///
/// **Without an owner, everybody who can use the storage can read all checkpoints in it.** When a program works for more than one
/// person, give the storage an [`DataOwner`](CosmosCheckpointStorageBuilder::owner), and take [`for_owner`](Self::for_owner) for each
/// request. Then the owner is a part of the partition key and of each query, and an id of another person finds nothing.
///
/// A copy uses the same connection.
#[derive(Clone)]
pub struct CosmosCheckpointStorage {
    shared: Arc<Shared>,
    owner: Option<DataOwner>,
}

struct Shared {
    connected: Connected,
    is_closed: AtomicBool,
    /// The client closed to the end.
    ended: OnceCell<()>,
}

impl CosmosCheckpointStorage {
    /// Starts with the default settings.
    pub fn builder() -> CosmosCheckpointStorageBuilder {
        CosmosCheckpointStorageBuilder::default()
    }

    /// The same storage for another person. It sends nothing.
    ///
    /// # Errors
    ///
    /// The storage was built without an owner, so its container has another form, or a part of the owner is empty.
    pub fn for_owner(&self, owner: DataOwner) -> Result<Self> {
        owner.check()?;
        if self.owner.is_none() {
            let text = "The checkpoint storage was built without an owner. Give the builder an owner first.";
            return Err(Error::new(ErrorKind::InvalidValue, text));
        }
        Ok(Self {
            shared: Arc::clone(&self.shared),
            owner: Some(owner),
        })
    }

    /// The name of the database. It is empty when the program gave the container.
    #[must_use]
    pub fn database_name(&self) -> &str {
        &self.shared.connected.database
    }

    /// The name of the container. It is empty when the program gave the container.
    #[must_use]
    pub fn container_name(&self) -> &str {
        &self.shared.connected.container
    }

    /// The ids of the checkpoints that follow directly after another one, in order of time.
    ///
    /// # Errors
    ///
    /// The service did not answer the query.
    pub async fn ids_after(&self, workflow_name: &str, checkpoint_id: &str) -> Result<Vec<String>> {
        let filter = " AND c.previous_checkpoint_id = @previous_checkpoint_id";
        let query = self.of_workflow("c.checkpoint_id", workflow_name, filter, "ASC");
        let query = query.with("@previous_checkpoint_id", checkpoint_id);
        Ok(ids(&self.open().await?.query(&query).await?))
    }

    /// Ends the work, also of all copies. Later operations fail. It closes only a client that the storage made itself.
    pub async fn close(&self) {
        self.shared.is_closed.store(true, Ordering::Release);
        if let Some(client) = &self.shared.connected.owned {
            // A close that the caller drops does not count: the next one closes again.
            self.shared.ended.get_or_init(|| client.close()).await;
        }
    }

    async fn open(&self) -> Result<Arc<dyn Container>> {
        mark_feature_used(features::AZURE_COSMOS);
        if self.shared.is_closed.load(Ordering::Acquire) {
            let text = "The checkpoint storage in Azure Cosmos DB is closed.";
            return Err(Error::new(ErrorKind::Storage, text));
        }
        self.shared.connected.open().await
    }

    fn partition(&self, workflow_name: &str) -> PartitionKey {
        match &self.owner {
            Some(owner) => owner.partition(workflow_name),
            None => PartitionKey::new(workflow_name),
        }
    }

    /// A query that sees only the documents of the owner. A storage without an owner does not see the ones that have one.
    fn query(&self, select: &str, condition: &str, rest: &str, scope: Scope) -> Query {
        let filter = match self.owner {
            Some(_) => DataOwner::FILTER,
            None => " AND NOT IS_DEFINED(c.tenant_id)",
        };
        let text = format!("SELECT {select} FROM c WHERE {condition}{filter}{rest}");
        let query = Query::new(text, scope);
        match &self.owner {
            Some(owner) => owner.add_to(query),
            None => query,
        }
    }

    fn of_workflow(&self, select: &str, name: &str, filter: &str, order: &str) -> Query {
        let condition = format!("c.workflow_name = @workflow_name{filter}");
        let order = format!(" ORDER BY c.timestamp {order}");
        let scope = Scope::Partition(self.partition(name));
        self.query(select, &condition, &order, scope)
            .with("@workflow_name", name)
    }

    /// The document of a checkpoint. A caller gives only the id, and two workflows can have the same one.
    async fn find(&self, select: &str, checkpoint_id: &str) -> Result<Option<Value>> {
        let condition = "c.checkpoint_id = @checkpoint_id";
        let query = self.query(select, condition, "", Scope::All);
        let query = query.with("@checkpoint_id", checkpoint_id);
        let mut found = self.open().await?.query(&query).await?;
        if found.len() > 1 {
            let names: Vec<_> = found.iter().filter_map(workflow_name).collect();
            return Err(failed(format!(
                "Multiple checkpoints found with ID {checkpoint_id} across workflows: {}. Use the list of one workflow instead.",
                names.join(", ")
            )));
        }
        Ok(found.pop())
    }

    async fn save_one(&self, checkpoint: &WorkflowCheckpoint) -> Result<String> {
        // Before the first request, so a refused checkpoint creates no container.
        let document = document::write(checkpoint, self.owner.as_ref())?;
        let container = self.open().await?;
        let partition = self.partition(&checkpoint.workflow_name);
        let operations = [Operation::Upsert(document)];
        let mut tries = 0;
        // The same document two times is the same as one time.
        while let Err(error) = container.batch(&partition, &operations).await {
            tries += 1;
            if error.kind() != CosmosErrorKind::Unclear || tries >= MOST_TRIES {
                return Err(error.into());
            }
            pause(tries).await;
        }
        Ok(checkpoint.checkpoint_id.clone())
    }

    async fn load_one(&self, checkpoint_id: &str) -> Result<WorkflowCheckpoint> {
        let found = self.find("*", checkpoint_id).await?;
        let missing = || failed(format!("No checkpoint found with ID {checkpoint_id}"));
        document::read(found.ok_or_else(missing)?)
    }

    async fn list_all(&self, workflow_name: &str) -> Result<Vec<WorkflowCheckpoint>> {
        let query = self.of_workflow("*", workflow_name, "", "ASC");
        let found = self.open().await?.query(&query).await?;
        let mut checkpoints = Vec::with_capacity(found.len());
        for document in found {
            // The text of an error can repeat a value of the state, so it is not in the log.
            let id = document.get("checkpoint_id").and_then(Value::as_str);
            let id = id.unwrap_or_default().to_owned();
            match document::read(document) {
                Ok(checkpoint) => checkpoints.push(checkpoint),
                Err(_) => {
                    tracing::warn!(checkpoint_id = %id, "Failed to decode a checkpoint document.");
                }
            }
        }
        Ok(checkpoints)
    }

    /// One query reads the newest checkpoints. So a save or a delete at the same time cannot lead to an old one, or to none.
    async fn newest(&self, workflow_name: &str) -> Result<Option<WorkflowCheckpoint>> {
        let container = self.open().await?;
        let mut count = FIRST_LOOK;
        loop {
            let select = format!("TOP {count} *");
            let query = self.of_workflow(&select, workflow_name, "", "DESC");
            let mut found = container.query(&query).await?;
            let is_all = found.len() < count;
            let time = |document: &Value| document.get("timestamp").cloned();
            let newest = found.first().and_then(time);
            let same = found.iter().take_while(|one| time(one) == newest).count();
            if same == found.len() && !is_all {
                // All of them have the same time, so there can be more.
                count = count.saturating_mul(4);
                continue;
            }
            found.truncate(same);
            let checkpoints: Result<Vec<_>> = found.into_iter().map(document::read).collect();
            return Ok(latest_checkpoint(checkpoints?));
        }
    }

    async fn delete_one(&self, checkpoint_id: &str) -> Result<bool> {
        let Some(found) = self.find("c.id, c.workflow_name", checkpoint_id).await? else {
            return Ok(false);
        };
        let id = found.get("id").and_then(Value::as_str);
        let (Some(id), Some(name)) = (id, workflow_name(&found)) else {
            return Ok(false);
        };
        let partition = self.partition(name);
        let operations = [Operation::Delete { id: id.to_owned() }];
        let container = self.open().await?;
        let mut tries = 0;
        while let Err(error) = container.batch(&partition, &operations).await {
            match error.kind() {
                // After a lost answer, it was most likely the first try that deleted it.
                CosmosErrorKind::NotFound if error.operation().is_some() => return Ok(tries > 0),
                CosmosErrorKind::Unclear if tries + 1 < MOST_TRIES => {}
                _ => return Err(error.into()),
            }
            tries += 1;
            pause(tries).await;
        }
        Ok(true)
    }
}

fn workflow_name(document: &Value) -> Option<&str> {
    document.get("workflow_name").and_then(Value::as_str)
}

fn ids(found: &[Value]) -> Vec<String> {
    let id = |document: &Value| Some(document.get("checkpoint_id")?.as_str()?.to_owned());
    found.iter().filter_map(id).collect()
}

impl CheckpointStorage for CosmosCheckpointStorage {
    fn save<'a>(&'a self, checkpoint: &'a WorkflowCheckpoint) -> BoxFuture<'a, Result<String>> {
        Box::pin(self.save_one(checkpoint))
    }

    fn load<'a>(&'a self, checkpoint_id: &'a str) -> BoxFuture<'a, Result<WorkflowCheckpoint>> {
        Box::pin(self.load_one(checkpoint_id))
    }

    /// In order of time. A document that is no checkpoint is left out, with a warning in the log.
    fn list<'a>(
        &'a self,
        workflow_name: &'a str,
    ) -> BoxFuture<'a, Result<Vec<WorkflowCheckpoint>>> {
        Box::pin(self.list_all(workflow_name))
    }

    fn delete<'a>(&'a self, checkpoint_id: &'a str) -> BoxFuture<'a, Result<bool>> {
        Box::pin(self.delete_one(checkpoint_id))
    }

    fn latest<'a>(
        &'a self,
        workflow_name: &'a str,
    ) -> BoxFuture<'a, Result<Option<WorkflowCheckpoint>>> {
        Box::pin(self.newest(workflow_name))
    }

    /// In order of time.
    fn list_ids<'a>(&'a self, workflow_name: &'a str) -> BoxFuture<'a, Result<Vec<String>>> {
        Box::pin(async move {
            let query = self.of_workflow("c.checkpoint_id", workflow_name, "", "ASC");
            Ok(ids(&self.open().await?.query(&query).await?))
        })
    }
}

impl fmt::Debug for CosmosCheckpointStorage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CosmosCheckpointStorage")
            .field("database", &self.shared.connected.database)
            .field("container", &self.shared.connected.container)
            .field("owner", &self.owner)
            .finish_non_exhaustive()
    }
}

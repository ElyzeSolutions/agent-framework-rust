//! The claim of a turn on its conversation, and the checkpoints that it writes under this claim.

use std::collections::{BTreeMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_workflows::{CheckpointStorage, RequestInfo, Workflow, WorkflowCheckpoint};
use serde_json::Value;

use super::bindings::{Bindings, Marked};
use super::checkpoints::damaged;
use super::conflict::WorkflowConflict;
use super::state::Head;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(super) fn misuse(text: &str) -> Error {
    Error::new(ErrorKind::Workflow, text)
}

/// Which head this request knows, and whether the conversation is its own now.
pub(super) struct Claim {
    pub(super) bindings: Bindings,
    state: Mutex<(Option<Marked<Head>>, bool)>,
}

impl Claim {
    pub(super) fn new(bindings: Bindings, head: Option<Marked<Head>>) -> Self {
        let state = Mutex::new((head, false));
        Self { bindings, state }
    }

    pub(super) fn head(&self) -> Option<Marked<Head>> {
        lock(&self.state).0.clone()
    }

    /// Writes the head over the one that this request knows. `is_held` says whether the conversation is its own then.
    pub(super) async fn save(&self, head: Head, is_held: bool) -> Result<()> {
        let known = self.head().map(|head| head.etag);
        let saved = self.bindings.save_head(head, known.as_deref()).await?;
        *lock(&self.state) = (Some(saved), is_held);
        Ok(())
    }

    /// Fails when another request has taken the conversation.
    pub(super) async fn check(&self) -> Result<()> {
        let (known, is_held) = lock(&self.state).clone();
        let known = known.filter(|_| is_held);
        let known = known.ok_or_else(|| misuse("The workflow turn has not been claimed."))?;
        let head = &known.value;
        let conversation = head.conversation_id.as_deref();
        let current = self.bindings.head(&head.lineage_id, conversation).await?;
        if current.is_some_and(|current| current == known && !current.value.blocked) {
            Ok(())
        } else {
            Err(WorkflowConflict::advanced().into())
        }
    }
}

/// The last checkpoint of this turn.
#[derive(Clone)]
pub(super) struct Written {
    pub(super) id: String,
    pub(super) pending: BTreeMap<String, RequestInfo>,
    /// No message waits, so only an answer of the caller can start another round.
    pub(super) is_idle: bool,
}

#[derive(Default)]
struct Notes {
    last: Option<Written>,
    ids: HashSet<String>,
    failure: Option<Error>,
}

/// Writes the checkpoints of one turn. It remembers what it wrote, so an answer never gets the checkpoint of another turn.
pub(super) struct Writes {
    pub(super) storage: Arc<dyn CheckpointStorage>,
    claim: Arc<Claim>,
    /// The checkpoint that the turn begins with.
    start: Option<WorkflowCheckpoint>,
    /// What each checkpoint of the turn has in its metadata.
    metadata: JsonMap,
    notes: Mutex<Notes>,
}

impl Writes {
    pub(super) fn new(
        storage: Arc<dyn CheckpointStorage>,
        claim: Arc<Claim>,
        start: Option<WorkflowCheckpoint>,
        metadata: JsonMap,
    ) -> Self {
        Self {
            storage,
            claim,
            start,
            metadata,
            notes: Mutex::default(),
        }
    }

    pub(super) fn last(&self) -> Option<Written> {
        lock(&self.notes).last.clone()
    }

    pub(super) fn has_written(&self, id: &str) -> bool {
        lock(&self.notes).ids.contains(id)
    }

    /// The problem of a save. The workflow itself goes on without a checkpoint, but a turn must not: its answer would get an older one.
    pub(super) fn failure(&self) -> Result<()> {
        lock(&self.notes).failure.take().map_or(Ok(()), Err)
    }

    async fn write(&self, checkpoint: &WorkflowCheckpoint) -> Result<()> {
        self.claim.check().await?;
        check_sessions(&checkpoint.state)?;
        let id = if self.metadata.is_empty() {
            self.storage.save(checkpoint).await?
        } else {
            let mut checkpoint = checkpoint.clone();
            checkpoint.metadata.extend(self.metadata.clone());
            self.storage.save(&checkpoint).await?
        };
        if id != checkpoint.checkpoint_id {
            return Err(damaged(
                "Workflow checkpoint storage acknowledged a different checkpoint.",
            ));
        }
        let mut notes = lock(&self.notes);
        notes.ids.insert(id.clone());
        notes.last = Some(Written {
            id,
            pending: checkpoint.pending_request_info_events.clone(),
            is_idle: checkpoint.messages.values().all(Vec::is_empty),
        });
        Ok(())
    }
}

impl CheckpointStorage for Writes {
    fn save<'a>(&'a self, checkpoint: &'a WorkflowCheckpoint) -> BoxFuture<'a, Result<String>> {
        Box::pin(async move {
            if let Err(error) = self.write(checkpoint).await {
                lock(&self.notes).failure.get_or_insert(error);
                return Err(damaged("The host did not save the checkpoint."));
            }
            Ok(checkpoint.checkpoint_id.clone())
        })
    }

    fn load<'a>(&'a self, checkpoint_id: &'a str) -> BoxFuture<'a, Result<WorkflowCheckpoint>> {
        // The host has checked this one. The store could have another one under the id now.
        let start = self.start.as_ref();
        match start.filter(|start| start.checkpoint_id == checkpoint_id) {
            Some(start) => Box::pin(std::future::ready(Ok(start.clone()))),
            None => self.storage.load(checkpoint_id),
        }
    }

    fn list<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<Vec<WorkflowCheckpoint>>> {
        self.storage.list(name)
    }

    fn delete<'a>(&'a self, checkpoint_id: &'a str) -> BoxFuture<'a, Result<bool>> {
        self.storage.delete(checkpoint_id)
    }
}

const SERVICE_SESSION: &str =
    "The native workflow client stored a service session despite store=False.";

/// Finds a conversation of a model service in the state of a checkpoint. Another process could not go on with it, and the caller did
/// not allow it.
pub(super) fn check_sessions(state: &JsonMap) -> Result<()> {
    let executors = state.get("_executor_state").and_then(Value::as_object);
    executors
        .into_iter()
        .flat_map(JsonMap::values)
        .try_for_each(check_executor)
}

fn check_executor(state: &Value) -> Result<()> {
    let session = state.get("agent_session");
    let service = session.and_then(|session| session.get("service_session_id"));
    if service.is_some_and(|id| !id.is_null()) {
        return Err(misuse(SERVICE_SESSION));
    }
    let inner = state.get("sub_workflow_checkpoint");
    let inner = inner.and_then(|one| one.get("state")?.as_object());
    inner.map_or(Ok(()), check_sessions)
}

/// The same for a workflow that writes no checkpoint.
pub(super) async fn check_live_sessions(workflow: &Workflow) -> Result<()> {
    for executor in workflow.graph().executors() {
        if executor.agent().is_none() && executor.workflow().is_none() {
            continue;
        }
        if let Some(state) = executor.save_state().await? {
            check_executor(&Value::Object(state))?;
        }
    }
    Ok(())
}

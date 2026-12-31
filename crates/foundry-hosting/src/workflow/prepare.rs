//! Finds the saved state for a turn. Nothing here takes the conversation or runs the workflow.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::Result;
use agent_framework_workflows::{CheckpointStorage, Workflow, WorkflowCheckpoint};

use super::bindings::{Bindings, Marked, key};
use super::checkpoints::fingerprint;
use super::conflict::{ConflictKind, WorkflowConflict};
use super::run::HostedWorkflowRun;
use super::state::{Binding, Head, Record, Status, damaged};
use super::writes::{Claim, check_sessions};
use super::{CheckpointStores, FoundryCheckpoints};
use crate::config::wrong;
use crate::store::StateStores;
use crate::{InvalidHostedRequest, RequestContext, RequestScope};

/// Another request writes the head and its record one after the other. In between only the head is there.
const CLAIM_TIME: Duration = Duration::from_secs(1);

/// Which turn a request makes, and what it continues.
#[derive(Debug, Clone, Default)]
pub struct TurnRequest {
    /// The id of the new answer.
    pub response_id: String,
    /// Goes on after this answer. It must be the last one of its conversation.
    pub previous_response_id: Option<String>,
    /// Goes on with this conversation. It cannot stand together with an earlier answer.
    pub conversation_id: Option<String>,
    /// The name of a conversation that the protocol gives, for example the session of the sandbox. Without one, the first answer names
    /// it.
    pub lineage_id: Option<String>,
    /// The caller wants nothing saved.
    pub is_stateless: bool,
    /// The service gives the same request again after the process stopped.
    pub is_recovery: bool,
    /// A request for an answer that is finished gives this answer again. Without it, it is an error.
    pub replays_finished: bool,
}

/// The saved states of workflows. A host has one for all its requests.
#[derive(Clone)]
pub struct WorkflowStates {
    stores: Arc<dyn StateStores>,
    checkpoints: Arc<dyn CheckpointStores>,
    deletes_old: bool,
}

impl fmt::Debug for WorkflowStates {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WorkflowStates")
            .field("deletes_old", &self.deletes_old)
            .finish_non_exhaustive()
    }
}

impl WorkflowStates {
    /// Keeps the states and the checkpoints in these stores.
    pub fn new(stores: Arc<dyn StateStores>) -> Self {
        Self {
            checkpoints: Arc::new(FoundryCheckpoints::new(Arc::clone(&stores))),
            stores,
            deletes_old: false,
        }
    }

    /// Keeps the checkpoints in another place.
    #[must_use]
    pub fn with_checkpoints(mut self, checkpoints: Arc<dyn CheckpointStores>) -> Self {
        self.checkpoints = checkpoints;
        self
    }

    /// Deletes the states that nobody can continue any more. The turn before the current one stays. Without it everything stays, and
    /// each answer can be read again.
    #[must_use]
    pub const fn delete_old(mut self, is_on: bool) -> Self {
        self.deletes_old = is_on;
        self
    }

    /// Reads the state for a turn. It changes nothing, except that it closes a conversation whose last turn stopped in the middle.
    ///
    /// # Errors
    ///
    /// - [`InvalidHostedRequest`]: the request continues something that this user does not have here.
    /// - [`WorkflowConflict`]: the state has gone on, or its last turn did not end.
    /// - Each other error is not for the caller.
    pub async fn prepare(
        &self,
        workflow: Workflow,
        scope: &RequestScope,
        context: &RequestContext,
        request: &TurnRequest,
    ) -> Result<HostedWorkflowRun> {
        check_request(&workflow, request)?;
        let bindings = Bindings::new(Arc::clone(&self.stores), scope.clone());
        let mut found = Found {
            binding: first_binding(&workflow, scope, request),
            is_recovery: request.is_recovery,
            ..Found::default()
        };
        if !request.is_stateless {
            found.read(&bindings, &workflow, request).await?;
            let name = format!("{}:{}", scope.storage_key(), found.binding.lineage_id);
            let id = key("native", &name)?;
            let storage = self.checkpoints.for_request(Some(scope), &id, context)?;
            if let Some(previous) = &found.previous {
                found.checkpoint = Some(load(&*storage, &workflow, previous).await?);
            }
            found.storage = Some(storage);
        }
        let claim = Claim::new(bindings, found.head.take());
        Ok(HostedWorkflowRun::new(
            workflow,
            claim,
            found,
            self.deletes_old,
        ))
    }
}

fn check_request(workflow: &Workflow, request: &TurnRequest) -> Result<()> {
    let refuse = |text: &str| Err(InvalidHostedRequest::continuation(text).into());
    if workflow.name().is_empty() || request.response_id.is_empty() {
        return Err(wrong(
            "Native workflows require a stable, non-empty workflow name and the ID of the response.",
        ));
    }
    let continues = request.previous_response_id.is_some() || request.conversation_id.is_some();
    if request.previous_response_id.is_some() && request.conversation_id.is_some() {
        return refuse("A workflow turn cannot combine previous_response_id and conversation.");
    }
    if request.is_stateless && (request.is_recovery || continues) {
        return refuse(
            "store=false workflow requests cannot continue stored state; start a one-shot turn.",
        );
    }
    Ok(())
}

fn first_binding(workflow: &Workflow, scope: &RequestScope, request: &TurnRequest) -> Binding {
    let lineage = request.lineage_id.as_ref().filter(|id| !id.is_empty());
    Binding {
        response_id: request.response_id.clone(),
        checkpoint_id: None,
        lineage_id: lineage.unwrap_or(&request.response_id).clone(),
        workflow_name: workflow.name().to_owned(),
        graph_hash: workflow.signature_hash().to_owned(),
        scope_key: scope.storage_key(),
        checkpoint_hash: None,
        conversation_id: request.conversation_id.clone(),
        previous_response_id: request.previous_response_id.clone(),
    }
}

/// Reads the checkpoint of a binding and checks that nobody changed it.
async fn load(
    storage: &dyn CheckpointStorage,
    workflow: &Workflow,
    binding: &Binding,
) -> Result<WorkflowCheckpoint> {
    let fits_graph =
        binding.workflow_name == workflow.name() && binding.graph_hash == workflow.signature_hash();
    if !fits_graph {
        return Err(WorkflowConflict::new(
            ConflictKind::Continuation,
            "The stored workflow graph is incompatible. Rebuild its original graph or start a fresh lineage.",
        )
        .into());
    }
    let id = binding.checkpoint_id.as_deref();
    let id = id.ok_or_else(|| damaged("The workflow response has no acknowledged checkpoint."))?;
    let checkpoint = storage.load(id).await?;
    let is_same = is_of(&checkpoint, id, workflow)
        && Some(fingerprint(&checkpoint)?) == binding.checkpoint_hash;
    if !is_same {
        return Err(damaged(
            "The exact workflow checkpoint does not match its response binding.",
        ));
    }
    check_sessions(&checkpoint.state)?;
    Ok(checkpoint)
}

pub(super) fn is_of(checkpoint: &WorkflowCheckpoint, id: &str, workflow: &Workflow) -> bool {
    checkpoint.checkpoint_id == id
        && checkpoint.workflow_name == workflow.name()
        && checkpoint.graph_signature_hash == workflow.signature_hash()
}

/// What the store has for a turn.
pub(super) struct Found {
    /// The new answer.
    pub(super) binding: Binding,
    pub(super) is_recovery: bool,
    /// The record of this answer itself.
    pub(super) record: Option<Marked<Record>>,
    pub(super) head: Option<Marked<Head>>,
    /// The answer whose checkpoint the turn begins with.
    previous: Option<Binding>,
    /// The record before this answer.
    pub(super) before: Option<Record>,
    pub(super) checkpoint: Option<WorkflowCheckpoint>,
    pub(super) storage: Option<Arc<dyn CheckpointStorage>>,
    pub(super) is_past: bool,
    pub(super) is_finished: bool,
}

impl Default for Found {
    fn default() -> Self {
        Self {
            binding: Binding {
                response_id: String::new(),
                checkpoint_id: None,
                lineage_id: String::new(),
                workflow_name: String::new(),
                graph_hash: String::new(),
                scope_key: String::new(),
                checkpoint_hash: None,
                conversation_id: None,
                previous_response_id: None,
            },
            is_recovery: false,
            record: None,
            head: None,
            previous: None,
            before: None,
            checkpoint: None,
            storage: None,
            is_past: false,
            is_finished: false,
        }
    }
}

impl Found {
    async fn read(
        &mut self,
        bindings: &Bindings,
        workflow: &Workflow,
        request: &TurnRequest,
    ) -> Result<()> {
        let own = bindings.response(&request.response_id).await?;
        let is_done = |own: &Marked<Record>| own.value.status == Status::Completed;
        self.is_recovery |= request.replays_finished && own.as_ref().is_some_and(is_done);
        if let Some(own) = own {
            if !self.is_recovery {
                return Err(WorkflowConflict::new(
                    ConflictKind::Continuation,
                    "This workflow response already exists; retrieve it instead of executing it again.",
                )
                .into());
            }
            self.binding = own.value.binding.clone();
            self.record = Some(own);
        } else if let Some(previous) = &request.previous_response_id {
            self.follow(bindings, previous).await?;
        }
        let conversation = self.binding.conversation_id.as_deref();
        self.head = bindings
            .head(&self.binding.lineage_id, conversation)
            .await?;
        if self.is_recovery {
            self.recover(bindings).await?;
            self.previous = Some(self.binding.clone());
            return Ok(());
        }
        self.go_on(bindings, workflow).await
    }

    /// Finds the conversation of an earlier answer.
    async fn follow(&mut self, bindings: &Bindings, previous: &str) -> Result<()> {
        let refuse = |text: &str| Err(InvalidHostedRequest::continuation(text).into());
        let record = bindings.response(previous).await?.map(|found| found.value);
        let Some(record) = record.filter(|record| record.status == Status::Completed) else {
            return refuse(
                "The previous response has no completed workflow checkpoint in this trusted scope.",
            );
        };
        if record.binding.conversation_id.is_some() {
            return refuse(
                "A named workflow conversation cannot be forked through previous_response_id.",
            );
        }
        self.binding
            .lineage_id
            .clone_from(&record.binding.lineage_id);
        self.previous = Some(record.binding.clone());
        self.before = Some(record);
        Ok(())
    }

    /// The new turn goes on after the last finished one.
    async fn go_on(&mut self, bindings: &Bindings, workflow: &Workflow) -> Result<()> {
        let Some(mut head) = self.head.take() else {
            if self.previous.is_some() {
                let text = "The workflow lineage authority is unavailable in this trusted scope.";
                return Err(InvalidHostedRequest::continuation(text).into());
            }
            return Ok(());
        };
        if head.value.blocked {
            return Err(WorkflowConflict::blocked().into());
        }
        if head.value.response_id.is_some() {
            head = close_claim(bindings, workflow, head).await?;
        }
        let last = head.value.binding.clone();
        if self.previous.is_some() && self.previous != last {
            return Err(WorkflowConflict::new(
                ConflictKind::Continuation,
                "This workflow continuation is stale or forked; use its current response.",
            )
            .into());
        }
        if let Some(last) = &last {
            let record = bindings.response(&last.response_id).await?;
            let record = record.map(|found| found.value);
            let fits = |one: &Record| one.status == Status::Completed && one.binding == *last;
            let record = record.filter(fits).ok_or_else(|| {
                damaged("The workflow head has no exact completed response binding.")
            })?;
            self.before = Some(record);
        }
        self.binding.lineage_id.clone_from(&head.value.lineage_id);
        self.binding.previous_response_id = last.as_ref().map(|last| last.response_id.clone());
        self.previous = last;
        self.head = Some(head);
        Ok(())
    }
}

/// Looks at a conversation that another request has. When that request finished, or stopped, this one closes its work.
async fn close_claim(
    bindings: &Bindings,
    workflow: &Workflow,
    head: Marked<Head>,
) -> Result<Marked<Head>> {
    let busy = || {
        let text = "This workflow has an in-flight turn. Wait for it or start a fresh lineage.";
        WorkflowConflict::new(ConflictKind::Advanced, text).into()
    };
    let claim = &head.value;
    let (Some(id), Some(owner)) = (claim.response_id.clone(), claim.owner.clone()) else {
        return Err(busy());
    };
    let mut record = bindings.response(&id).await?;
    if record.is_none() {
        tokio::time::sleep(CLAIM_TIME).await;
        record = bindings.response(&id).await?;
    }
    let Some(record) = record else {
        let binding = Binding {
            response_id: id,
            checkpoint_id: None,
            lineage_id: claim.lineage_id.clone(),
            workflow_name: workflow.name().to_owned(),
            graph_hash: workflow.signature_hash().to_owned(),
            scope_key: bindings.scope_key(),
            checkpoint_hash: None,
            conversation_id: claim.conversation_id.clone(),
            previous_response_id: claim.binding.as_ref().map(|one| one.response_id.clone()),
        };
        return Err(bindings.block(binding, owner, head).await?);
    };
    let record = record.value;
    match record.status {
        Status::Active => Err(busy()),
        // The request stopped before its last write.
        Status::Blocked => Err(bindings.block_head(head).await?),
        Status::Completed => {
            let done = Head::finished(&record.binding);
            bindings.save_head(done, Some(&head.etag)).await
        }
    }
}

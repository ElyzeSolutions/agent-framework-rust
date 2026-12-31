//! One turn of a hosted workflow, from the check of the input to the saved answer.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use agent_framework_core::types::{JsonMap, Result};
use agent_framework_workflows::{
    DataValue, RequestInfo, RunValues, Workflow, WorkflowCheckpoint, WorkflowRun,
};
use uuid::Uuid;

use super::bindings::Marked;
use super::checkpoints::fingerprint;
use super::events::WorkflowEvents;
use super::options::{TurnOptions, check_agents};
use super::prepare::{Found, is_of};
use super::replies::{check_input, check_replies};
use super::state::{Binding, Head, Record, Status, damaged};
use super::turn::{TurnAction, WorkflowTurn};
use super::writes::{Claim, Writes, check_sessions, misuse};
use crate::InvalidHostedRequest;

/// One turn of a workflow for one request.
///
/// A host calls the steps in this order:
///
/// 1. [`check_turn`](Self::check_turn), or [`check_recovery`](Self::check_recovery) after a restart. Nothing is taken yet.
/// 2. [`claim`](Self::claim): from now on no other request can go on with this conversation, and no answer counts a second time.
/// 3. [`start`](Self::start), and read the events. After each round, [`stage`](Self::stage) saves what the caller got so far together
///    with the checkpoint. Do it before you send the events of the round.
/// 4. [`commit`](Self::commit) after the last event, before the caller learns that the answer is complete.
///
/// After a failure or a stop call [`abort`](Self::abort). Then nobody can go on with the conversation: an answer of a person or an effect
/// of a tool could count two times.
pub struct HostedWorkflowRun {
    workflow: Workflow,
    pub(super) claim: Arc<Claim>,
    pub(super) binding: Binding,
    pub(super) record: Option<Marked<Record>>,
    before: Option<Record>,
    approvals: BTreeMap<String, String>,
    pub(super) checkpoint: Option<WorkflowCheckpoint>,
    storage: Option<Arc<dyn agent_framework_workflows::CheckpointStorage>>,
    pub(super) writes: Option<Arc<Writes>>,
    work: Option<Work>,
    pub(super) deletes_old: bool,
    kind: Kind,
    pub(super) is_claimed: bool,
    is_restored: bool,
    pub(super) is_finished: Arc<AtomicBool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    New,
    /// The same request comes again.
    Recovery,
    /// The same request comes again, and the conversation has gone on since then.
    Past,
}

/// What the workflow does in this turn.
struct Work {
    action: Option<TurnAction>,
    options: TurnOptions,
    values: RunValues,
}

impl fmt::Debug for HostedWorkflowRun {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HostedWorkflowRun")
            .field("response_id", &self.binding.response_id)
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

impl HostedWorkflowRun {
    pub(super) fn new(workflow: Workflow, claim: Claim, found: Found, deletes_old: bool) -> Self {
        let loaded = found.record.as_ref().map(|own| &own.value);
        let loaded = loaded.or(found.before.as_ref());
        let approvals = loaded.and_then(|record| record.approvals.clone());
        Self {
            workflow,
            approvals: approvals.unwrap_or_default(),
            claim: Arc::new(claim),
            binding: found.binding,
            record: found.record,
            before: found.before,
            checkpoint: found.checkpoint,
            storage: found.storage,
            writes: None,
            work: None,
            deletes_old,
            kind: match (found.is_past, found.is_recovery) {
                (true, _) => Kind::Past,
                (false, true) => Kind::Recovery,
                (false, false) => Kind::New,
            },
            is_claimed: false,
            is_restored: false,
            is_finished: Arc::new(AtomicBool::new(found.is_finished)),
        }
    }

    /// The workflow of this turn.
    #[must_use]
    pub const fn workflow(&self) -> &Workflow {
        &self.workflow
    }

    /// True when the state of the turn is saved.
    #[must_use]
    pub const fn is_stored(&self) -> bool {
        self.storage.is_some()
    }

    /// What this answer had when the process stopped, or the whole answer when it is finished.
    #[must_use]
    pub fn snapshot(&self) -> Option<&JsonMap> {
        self.record.as_ref()?.value.snapshot.as_ref()
    }

    /// The answer before this one in the conversation.
    #[must_use]
    pub fn previous_snapshot(&self) -> Option<&JsonMap> {
        self.before.as_ref()?.snapshot.as_ref()
    }

    /// The questions that were open when the turn began, by the ids that the caller got for them.
    #[must_use]
    pub const fn approvals(&self) -> &BTreeMap<String, String> {
        &self.approvals
    }

    /// True when the answer is complete. Then [`start`](Self::start) runs nothing, and the host sends the snapshot.
    #[must_use]
    pub fn has_finished_answer(&self) -> bool {
        let own = self.record.as_ref();
        own.is_some_and(|own| own.value.status == Status::Completed)
    }

    /// The open questions of the last checkpoint.
    #[must_use]
    pub fn pending(&self) -> BTreeMap<String, RequestInfo> {
        let written = self.writes.as_ref().and_then(|writes| writes.last());
        match (written, &self.checkpoint) {
            (Some(written), _) => written.pending,
            (None, Some(start)) => start.pending_request_info_events.clone(),
            (None, None) => BTreeMap::new(),
        }
    }

    /// True when this turn wrote a checkpoint and the last one has no work and no question, so the workflow is at its end.
    #[must_use]
    pub fn is_at_end(&self) -> bool {
        let written = self.writes.as_ref().and_then(|writes| writes.last());
        written.is_some_and(|written| written.is_idle && written.pending.is_empty())
    }

    /// The id of the last checkpoint that this turn wrote, or of the one that it begins with.
    #[must_use]
    pub fn checkpoint_id(&self) -> Option<String> {
        let written = self.writes.as_ref().and_then(|writes| writes.last());
        let written = written.map(|written| written.id);
        written.or_else(|| Some(self.checkpoint.as_ref()?.checkpoint_id.clone()))
    }

    /// Checks everything that the turn gives, before it takes the conversation. After an error nothing has changed, and the caller can
    /// send another request.
    ///
    /// # Errors
    ///
    /// [`InvalidHostedRequest`] when the turn does not fit the open questions or the workflow. Another error when an agent of the
    /// workflow cannot run here.
    pub async fn check_turn(&mut self, turn: WorkflowTurn) -> Result<()> {
        let is_stored = self.is_stored();
        if self.is_recovery() {
            return Err(misuse("A recovered turn gets no new input."));
        }
        let options = TurnOptions::of(&turn)?;
        check_agents(&self.workflow, is_stored)?;
        match &turn.action {
            TurnAction::Input(input) => {
                check_input(&self.workflow, self.checkpoint.as_ref(), input)?;
                self.restore().await?;
            }
            TurnAction::Replies(replies) => {
                if self.checkpoint.is_none() {
                    let text = "Workflow replies require a pending stored checkpoint.";
                    return Err(InvalidHostedRequest::continuation(text).into());
                }
                self.restore().await?;
                check_replies(&self.workflow, &self.pending(), replies)?;
            }
        }
        self.work = Some(Work {
            action: Some(turn.action),
            options,
            values: turn.values,
        });
        Ok(())
    }

    /// The same for a turn that stopped in the middle. It goes on from its last checkpoint, with its own options and values. The input
    /// of the request does not count again.
    ///
    /// # Errors
    ///
    /// There is no such turn, or its options were more than plain values, so nobody can go on with it.
    pub fn check_recovery(&mut self) -> Result<()> {
        let checkpoint = self.checkpoint.as_ref().filter(|_| self.is_recovery());
        let checkpoint = checkpoint
            .ok_or_else(|| misuse("A recovery turn requires an exact restored checkpoint."))?;
        let options = if self.has_finished_answer() {
            TurnOptions::default()
        } else {
            check_agents(&self.workflow, true)?;
            TurnOptions::restore(&checkpoint.metadata)?
        };
        self.work = Some(Work {
            action: None,
            options,
            values: RunValues::new(),
        });
        Ok(())
    }

    /// The new input needs a workflow with the old state.
    async fn restore(&mut self) -> Result<()> {
        if !self.is_restored
            && let Some(checkpoint) = &self.checkpoint
        {
            self.workflow.restore(checkpoint.clone()).await?;
            self.is_restored = true;
        }
        Ok(())
    }

    /// Takes the conversation. Of two requests at the same time only one gets it.
    ///
    /// # Errors
    ///
    /// [`WorkflowConflict`](super::WorkflowConflict) when another request was faster.
    pub async fn claim(&mut self) -> Result<()> {
        let work = self.work.as_ref();
        let work = work.ok_or_else(|| misuse("Check the workflow turn before claiming it."))?;
        if self.is_claimed || self.is_past() {
            return Ok(());
        }
        let Some(storage) = &self.storage else {
            self.is_claimed = true;
            return Ok(());
        };
        let writes = Writes::new(
            Arc::clone(storage),
            Arc::clone(&self.claim),
            self.checkpoint
                .as_ref()
                .filter(|_| self.is_recovery())
                .cloned(),
            work.options.save()?,
        );
        let owner = Uuid::new_v4().simple().to_string();
        let known = self.claim.head().map(|head| head.value);
        let known = known.unwrap_or_else(|| Head::new(&self.binding));
        let head = Head {
            response_id: Some(self.binding.response_id.clone()),
            owner: Some(owner.clone()),
            ..known
        };
        self.claim.save(head, true).await?;
        self.is_claimed = true;
        self.writes = Some(Arc::new(writes));
        let record = match self.record.as_ref().filter(|_| self.is_recovery()) {
            Some(own) => Record {
                owner,
                ..own.value.clone()
            },
            None => Record {
                binding: self.binding.clone(),
                owner,
                status: Status::Active,
                snapshot: None,
                approvals: None,
            },
        };
        self.save(record).await?;
        self.reclaim().await;
        Ok(())
    }

    fn is_recovery(&self) -> bool {
        self.kind != Kind::New
    }

    pub(super) fn is_past(&self) -> bool {
        self.kind == Kind::Past
    }

    pub(super) async fn save(&mut self, record: Record) -> Result<()> {
        let known = self.record.as_ref().map(|own| own.etag.as_str());
        let saved = self.claim.bindings.save_response(record, known).await?;
        self.record = Some(saved);
        Ok(())
    }

    /// Starts the workflow. The function can add more to the run, for example Rust values for the tools and a token that stops it.
    ///
    /// A finished answer runs nothing and gives no event.
    ///
    /// # Errors
    ///
    /// The turn has not claimed its conversation, or another request has it now.
    pub async fn start(
        &mut self,
        change: impl FnOnce(WorkflowRun) -> WorkflowRun,
    ) -> Result<WorkflowEvents> {
        let events = |stream| {
            let finished = Arc::clone(&self.is_finished);
            WorkflowEvents::new(stream, self.workflow.clone(), self.writes.clone(), finished)
        };
        if self.is_past() || self.has_finished_answer() {
            return Ok(events(None));
        }
        self.check_claim().await?;
        let work = self.work.take();
        let work = work.ok_or_else(|| misuse("The workflow turn runs only one time."))?;
        let run = match (work.action, &self.checkpoint) {
            (Some(TurnAction::Input(input)), _) => self.workflow.run(input).values(work.values),
            (Some(TurnAction::Replies(replies)), _) => {
                let run = self.workflow.resume().values(work.values);
                replies
                    .into_iter()
                    .fold(run, |run, (id, reply): (_, DataValue)| {
                        run.answer(id, reply)
                    })
            }
            (None, Some(start)) => self.workflow.resume().checkpoint(&start.checkpoint_id),
            (None, None) => return Err(misuse("A recovery turn has no checkpoint.")),
        };
        let run = match &self.writes {
            Some(writes) => run.storage(Arc::<Writes>::clone(writes)),
            None => run,
        };
        let run = change(work.options.give_to(run));
        Ok(events(Some(run.stream())))
    }

    pub(super) async fn check_claim(&self) -> Result<()> {
        if !self.is_claimed {
            return Err(misuse("The workflow turn has not been claimed."));
        }
        if self.is_stored() {
            self.claim.check().await?;
        }
        Ok(())
    }

    /// Saves what the caller got so far, together with the checkpoint `checkpoint_id` or the last one of this turn. After a restart the
    /// turn goes on from there. `approvals` are the ids of the caller for the open questions; without them the old ones stay.
    ///
    /// # Errors
    ///
    /// This turn did not write the checkpoint, or another request has the conversation now.
    pub async fn stage(
        &mut self,
        snapshot: JsonMap,
        approvals: Option<BTreeMap<String, String>>,
        checkpoint_id: Option<&str>,
    ) -> Result<()> {
        if !self.is_stored() {
            return Ok(());
        }
        let last = self.checkpoint_id();
        let id = checkpoint_id.map(str::to_owned).or(last).ok_or_else(|| {
            misuse("Output cannot be paired before a core checkpoint is acknowledged.")
        })?;
        let checkpoint = self.written(&id).await?;
        let pending = &checkpoint.pending_request_info_events;
        let mut asked = approvals.iter().flat_map(BTreeMap::values);
        if asked.any(|request| !pending.contains_key(request)) {
            return Err(damaged(
                "Approval authority must belong to this exact pending checkpoint.",
            ));
        }
        self.check_claim().await?;
        let own = self.record.as_ref().map(|own| own.value.clone());
        let own = own.ok_or_else(|| misuse("The workflow response pair has not been claimed."))?;
        let mut approvals = approvals.or(own.approvals).unwrap_or_default();
        approvals.retain(|_, request| pending.contains_key(request));
        let binding = Binding {
            checkpoint_id: Some(id),
            checkpoint_hash: Some(fingerprint(&checkpoint)?),
            ..self.binding.clone()
        };
        let record = Record {
            binding: binding.clone(),
            snapshot: Some(snapshot),
            approvals: Some(approvals),
            ..own
        };
        self.save(record).await?;
        self.binding = binding;
        self.check_claim().await
    }

    /// Reads a checkpoint of this turn back from the store.
    async fn written(&self, id: &str) -> Result<WorkflowCheckpoint> {
        let is_start = |start: &WorkflowCheckpoint| start.checkpoint_id == id;
        let writes = self.writes.as_ref().filter(|writes| {
            writes.has_written(id) || self.checkpoint.as_ref().is_some_and(is_start)
        });
        let writes = writes.ok_or_else(|| {
            damaged(
                "Output pairing requires a checkpoint acknowledged by this exact workflow turn.",
            )
        })?;
        let checkpoint = writes.storage.load(id).await?;
        if !is_of(&checkpoint, id, &self.workflow) {
            return Err(damaged(
                "The acknowledged workflow checkpoint identity changed.",
            ));
        }
        check_sessions(&checkpoint.state)?;
        Ok(checkpoint)
    }
}

//! The end of a turn: its answer counts, or nobody can go on with the conversation.

use std::sync::atomic::Ordering;

use agent_framework_core::types::{JsonMap, Result};

use super::conflict::{ConflictKind, WorkflowConflict};
use super::run::HostedWorkflowRun;
use super::state::{Head, Record, Status};
use super::writes::misuse;

impl HostedWorkflowRun {
    /// Closes the turn after its last event. The next turn can now go on. Give the last snapshot when [`stage`](Self::stage) did not
    /// have it yet.
    ///
    /// # Errors
    ///
    /// The workflow did not end, the last checkpoint has no snapshot, or another request has the conversation now.
    pub async fn commit(&mut self, snapshot: Option<JsonMap>) -> Result<()> {
        if self.is_past() {
            return Ok(());
        }
        if !self.is_finished.load(Ordering::Acquire) {
            return Err(misuse(
                "A workflow cannot commit before successful core finalization.",
            ));
        }
        if !self.is_stored() {
            return Ok(());
        }
        if let Some(snapshot) = snapshot {
            self.stage(snapshot, None, None).await?;
        }
        self.check_claim().await?;
        let own = self.record.as_ref().map(|own| own.value.clone());
        let is_last = self.binding.checkpoint_id == self.checkpoint_id();
        let own = own.filter(|own| is_last && own.snapshot.is_some());
        let own = own.ok_or_else(|| {
            misuse("The final workflow output has not been paired with its exact checkpoint.")
        })?;
        self.save(Record {
            status: Status::Completed,
            ..own
        })
        .await?;
        self.close_head().await?;
        self.is_claimed = false;
        Ok(())
    }

    async fn close_head(&self) -> Result<()> {
        let saved = self.claim.save(Head::finished(&self.binding), false);
        let Err(error) = saved.await else {
            return Ok(());
        };
        let is_conflict = WorkflowConflict::find(&error);
        if is_conflict.is_none_or(|conflict| conflict.kind() != ConflictKind::Advanced) {
            return Err(error);
        }
        // The next request saw that the answer is complete, and closed the head itself.
        let conversation = self.binding.conversation_id.as_deref();
        let bindings = &self.claim.bindings;
        let head = bindings
            .head(&self.binding.lineage_id, conversation)
            .await?;
        let last = head.and_then(|head| head.value.binding);
        if last.is_some_and(|last| last == self.binding) {
            Ok(())
        } else {
            Err(error)
        }
    }

    /// Ends the conversation after a failure or a stop. The next request gets an error that asks for a new conversation.
    ///
    /// # Errors
    ///
    /// Another request has the conversation now, or the store failed. Then the conversation still waits for this turn.
    pub async fn abort(&mut self) -> Result<()> {
        if !self.is_stored() || !self.is_claimed || self.is_past() {
            return Ok(());
        }
        if self.has_finished_answer() {
            // Only the head is missing. The next request closes it.
            return Ok(());
        }
        self.check_claim().await?;
        if let Some(own) = self.last_record().await? {
            if own.status == Status::Completed {
                return Ok(());
            }
            self.save(Record {
                status: Status::Blocked,
                ..own
            })
            .await?;
        }
        if let Some(head) = self.claim.head() {
            let blocked = Head {
                blocked: true,
                ..head.value
            };
            self.claim.save(blocked, false).await?;
        }
        self.is_claimed = false;
        Ok(())
    }

    /// The record of this turn as it is in the store. A save can be done there although the store said that it failed.
    async fn last_record(&mut self) -> Result<Option<Record>> {
        let Some(own) = &self.record else {
            return Ok(None);
        };
        let id = &own.value.binding.response_id;
        if let Some(now) = self.claim.bindings.response(id).await? {
            self.record = Some(now);
        }
        Ok(self.record.as_ref().map(|own| own.value.clone()))
    }
}

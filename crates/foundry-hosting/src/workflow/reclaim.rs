//! Deletes the states that nobody can continue any more.

use std::collections::HashSet;

use agent_framework_core::types::Result;

use super::bindings::Marked;
use super::conflict::WorkflowConflict;
use super::run::HostedWorkflowRun;
use super::state::{Record, Status, damaged};

impl HostedWorkflowRun {
    /// Runs after the claim is saved, and a failure of it is only a line in the log.
    ///
    /// It is always one turn behind: the turn that this one continues stays. A request that read the head before this claim then finds
    /// its state and loses with a conflict, and not with an error of the store. The oldest records go first, so after a failure the
    /// others still show the way to the rest.
    pub(super) async fn reclaim(&self) {
        if !self.deletes_old {
            return;
        }
        if let Err(error) = self.delete_old_states().await {
            if WorkflowConflict::find(&error).is_some() {
                // Another process did the same work. That is no problem, so nobody must look at it.
                tracing::debug!(
                    "Another request changed old native workflow state first; a later claim cleans it up"
                );
                return;
            }
            tracing::warn!(
                kind = ?error.kind(),
                "Failed to reclaim superseded native workflow state; a later claim can retry cleanup"
            );
        }
    }

    async fn delete_old_states(&self) -> Result<()> {
        let (Some(writes), bindings) = (&self.writes, &self.claim.bindings) else {
            return Ok(());
        };
        let mut kept: HashSet<String> = self.binding.checkpoint_id.iter().cloned().collect();
        kept.extend(self.checkpoint.iter().map(|one| one.checkpoint_id.clone()));
        let mut next = None;
        if let Some(id) = &self.binding.previous_response_id
            && let Some(continued) = bindings.response(id).await?
        {
            let binding = continued.value.binding;
            kept.extend(binding.checkpoint_id);
            next = binding.previous_response_id;
        }
        let storage = &writes.storage;
        for id in storage.list_ids(&self.binding.workflow_name).await? {
            if !kept.contains(&id) {
                storage.delete(&id).await?;
            }
        }
        let mut old: Vec<Marked<Record>> = Vec::new();
        let mut seen = HashSet::new();
        while let Some(id) = next.take() {
            if !seen.insert(id.clone()) {
                return Err(damaged(
                    "Invalid cycle in superseded workflow response lineage.",
                ));
            }
            let Some(record) = bindings.response(&id).await? else {
                break;
            };
            let binding = &record.value.binding;
            let is_ours = record.value.status == Status::Completed
                && binding.lineage_id == self.binding.lineage_id
                && binding.conversation_id == self.binding.conversation_id;
            if !is_ours {
                break;
            }
            next.clone_from(&binding.previous_response_id);
            old.push(record);
        }
        for record in old.iter().rev() {
            let id = &record.value.binding.response_id;
            bindings.delete_response(id, &record.etag).await?;
        }
        Ok(())
    }
}

//! The same request comes again after the process stopped.

use std::collections::HashSet;

use agent_framework_core::types::{Error, Result};

use super::bindings::{Bindings, Marked};
use super::conflict::WorkflowConflict;
use super::prepare::Found;
use super::state::{Binding, Head, Record, Status, damaged};

impl Bindings {
    /// Closes a conversation: nobody knows which effects its last turn had. It gives the error for the caller.
    pub(super) async fn block(
        &self,
        binding: Binding,
        owner: String,
        head: Marked<Head>,
    ) -> Result<Error> {
        let record = Record {
            binding,
            owner,
            status: Status::Blocked,
            snapshot: None,
            approvals: None,
        };
        self.save_response(record, None).await?;
        self.block_head(head).await
    }

    pub(super) async fn block_head(&self, head: Marked<Head>) -> Result<Error> {
        let blocked = Head {
            blocked: true,
            ..head.value
        };
        self.save_head(blocked, Some(&head.etag)).await?;
        Ok(WorkflowConflict::blocked().into())
    }

    /// True when the answer is in the conversation before or at `last`.
    async fn has_passed(&self, answer: &Binding, last: Option<&Binding>) -> Result<bool> {
        let mut seen = HashSet::new();
        let mut current = last.cloned();
        while let Some(binding) = current {
            if binding == *answer {
                return Ok(true);
            }
            let Some(earlier) = binding.previous_response_id.clone() else {
                return Ok(false);
            };
            if !seen.insert(binding.response_id) {
                return Ok(false);
            }
            let record = self.response(&earlier).await?.map(|found| found.value);
            let record = record.filter(|record| record.status == Status::Completed);
            current = record.map(|record| record.binding);
        }
        Ok(false)
    }
}

impl Found {
    /// Decides whether the turn goes on from its last checkpoint, is finished, or must stop here.
    pub(super) async fn recover(&mut self, bindings: &Bindings) -> Result<()> {
        let head = self.head.clone().ok_or_else(|| {
            damaged("The workflow recovery authority is unavailable; start a fresh lineage.")
        })?;
        let id = self.binding.response_id.clone();
        let Some(own) = self.record.clone() else {
            let owner = head.value.owner.clone();
            let owner = owner.filter(|_| head.value.is_claimed_for(&id));
            let owner = owner.ok_or_else(WorkflowConflict::advanced)?;
            self.binding.lineage_id.clone_from(&head.value.lineage_id);
            return Err(bindings.block(self.binding.clone(), owner, head).await?);
        };
        let is_claimed = head.value.is_claimed_for(&id);
        match own.value.status {
            Status::Blocked if is_claimed => Err(bindings.block_head(head).await?),
            Status::Blocked => Err(WorkflowConflict::blocked().into()),
            Status::Completed => {
                let last = head.value.binding.as_ref();
                self.is_past = bindings.has_passed(&own.value.binding, last).await?;
                // The process stopped between the record and the head.
                self.is_finished = !self.is_past && is_claimed;
                if self.is_past || self.is_finished {
                    Ok(())
                } else {
                    Err(WorkflowConflict::advanced().into())
                }
            }
            Status::Active if !is_claimed => Err(WorkflowConflict::advanced().into()),
            Status::Active => {
                let has_pair =
                    own.value.binding.checkpoint_id.is_some() && own.value.snapshot.is_some();
                if has_pair {
                    return Ok(());
                }
                // Nobody knows how far the first steps came, so they must not run again.
                let blocked = Record {
                    status: Status::Blocked,
                    ..own.value
                };
                bindings.save_response(blocked, Some(&own.etag)).await?;
                Err(bindings.block_head(head).await?)
            }
        }
    }
}

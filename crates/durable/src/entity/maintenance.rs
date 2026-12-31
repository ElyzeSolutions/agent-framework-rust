//! Operations without the agent.

use agent_framework_core::types::{Error, ErrorKind, Result};
use serde_json::json;

use super::notes::{GENERATION, generation_of};
use super::{FORGET_DELETION, HistoryMode, Settings, replace, session};
use crate::backend::EntitySignal;
use crate::retention::StateCapacityError;
use crate::state::SessionState;
use crate::time;
use crate::worker::{EntityCall, EntityReply, StateWrite};

impl Settings {
    /// Removes the conversation. The proofs of the finished turns stay, so no old request runs again.
    pub(super) fn reset(&self, call: &EntityCall) -> Result<EntityReply> {
        let old = self.open(call)?.state;
        session::source_id(&old, &call.entity.to_string())?;
        if let HistoryMode::Session(key) = &self.history {
            let keys = self.agent.history_keys();
            // An agent that says nothing keeps its messages in the session.
            if !keys.is_empty() && !keys.contains(key) {
                return Err(Error::new(
                    ErrorKind::Unsupported,
                    "Reset of external history requires a provider-owned clear operation.",
                ));
            }
        }
        let mut state = old.clone();
        state.clear()?;
        self.finish(&mut state, &old)?;
        Ok(replace(state, None))
    }

    /// Removes the answers whose time is over.
    pub(super) fn expire(&self, call: &EntityCall) -> Result<EntityReply> {
        let old = self.open(call)?.state;
        session::source_id(&old, &call.entity.to_string())?;
        let mut state = old.clone();
        let count = state.expire(self.now())?;
        if count == 0 {
            return Ok(EntityReply {
                result: Some(json!(0)),
                ..EntityReply::default()
            });
        }
        self.check_size(&state)?;
        Ok(replace(state, Some(json!(count))))
    }

    fn finish(&self, state: &mut SessionState, old: &SessionState) -> Result<()> {
        let now = self.now();
        state.expire(now)?;
        self.check_size(state)?;
        state.check_follows(old, now)
    }

    /// Removes the conversation with all proofs. A state that this program cannot read stays.
    pub(super) fn delete(&self, call: &EntityCall) -> Result<EntityReply> {
        let old = self.open(call)?.state;
        self.gone(call, &old)
    }

    /// Without a journal nothing stays. With one, the number of the conversation stays until no store can have notes of an older one:
    /// a request that comes again must not find them, and no removal of them may touch the notes of a new conversation.
    pub(super) fn gone(&self, call: &EntityCall, old: &SessionState) -> Result<EntityReply> {
        let Some(journal) = &self.journal else {
            return Ok(EntityReply {
                state: StateWrite::Delete,
                ..EntityReply::default()
            });
        };
        let mut mark = old.deleted()?;
        self.stamp(&mut mark);
        let mut signals = vec![Self::forget_later(call, old.generation()?)];
        // The time decides only how long the mark takes place. The notes went before.
        if let Some(end) = time::after(self.now(), journal.keep.saturating_mul(2)) {
            let input = json!({ GENERATION: mark.generation()? });
            let signal = EntitySignal::new(call.entity.clone(), FORGET_DELETION, Some(input));
            signals.push(signal.at(end.into()));
        }
        Ok(EntityReply {
            signals,
            ..replace(mark, None)
        })
    }

    /// Removes the mark of a deleted conversation. A new conversation keeps its number.
    pub(super) fn forget_deletion(&self, call: &EntityCall) -> Result<EntityReply> {
        let state = self.open(call)?.state;
        let is_same = state.is_unused() && state.generation()? == generation_of(call)?;
        Ok(EntityReply {
            state: if is_same {
                StateWrite::Delete
            } else {
                StateWrite::Keep
            },
            ..EntityReply::default()
        })
    }

    /// Nothing is removed here to make place, because all of it is proof.
    pub(super) fn check_size(&self, state: &SessionState) -> Result<()> {
        let budget = self.retention.max_bytes(self.state_limit);
        budget.map_or(Ok(()), |budget| StateCapacityError::check(state, budget))
    }
}

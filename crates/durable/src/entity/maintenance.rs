//! Operations without the agent.

use agent_framework_core::types::{Error, ErrorKind, Result};
use serde_json::json;

use super::{HistoryMode, Settings, replace, session};
use crate::retention::StateCapacityError;
use crate::state::SessionState;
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
    pub(super) async fn delete(&self, call: &EntityCall) -> Result<EntityReply> {
        self.open(call)?;
        Ok(self.gone(call).await)
    }

    pub(super) async fn gone(&self, call: &EntityCall) -> EntityReply {
        self.forget_session(&call.entity.to_string()).await;
        EntityReply {
            state: StateWrite::Delete,
            ..EntityReply::default()
        }
    }

    /// Nothing is removed here to make place, because all of it is proof.
    pub(super) fn check_size(&self, state: &SessionState) -> Result<()> {
        let budget = self.retention.max_bytes(self.state_limit);
        budget.map_or(Ok(()), |budget| StateCapacityError::check(state, budget))
    }
}

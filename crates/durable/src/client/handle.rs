//! One request that is on its way.

use std::fmt;
use std::time::Duration;

use agent_framework_core::ResponseFormat;
use agent_framework_core::types::Result;
use chrono::{DateTime, Utc};
use durabletask::EntityId;
use serde_json::Value;

use super::answers::{timed_out, unreadable};
use super::{DurableClient, RunAnswer};
use crate::names::AgentSessionId;
use crate::state::{EntryKind, SavedState, StoredResponse};

/// One read of the state must not take the whole time of the caller.
pub(super) const READ: Duration = Duration::from_secs(10);

/// One request to a durable agent.
///
/// The turn runs on a worker and does not need this value. After a restart, [`RemoteAgent::handle`](super::RemoteAgent::handle)
/// makes a new one from the address and the correlation id.
#[derive(Clone)]
pub struct RunHandle {
    pub(super) client: DurableClient,
    pub(super) address: AgentSessionId,
    pub(super) entity: EntityId,
    pub(super) correlation_id: String,
    pub(super) format: Option<ResponseFormat>,
}

impl RunHandle {
    /// The conversation.
    #[must_use]
    pub fn address(&self) -> &AgentSessionId {
        &self.address
    }

    /// The id of the request.
    #[must_use]
    pub fn correlation_id(&self) -> &str {
        &self.correlation_id
    }

    /// Looks one time. `None`: the turn did not end yet, or nobody knows this request.
    ///
    /// # Errors
    ///
    /// The scheduler did not answer. Look again later.
    pub async fn look(&self) -> Result<Option<RunAnswer>> {
        let state = self.client.backend.entity(&self.entity).await?;
        let Some(state) = state.filter(|state| !state.is_empty()) else {
            return Ok(None);
        };
        Ok(self.read(&state))
    }

    /// Looks one time whether the turn ended.
    pub(super) async fn look_end(&self) -> Result<Option<TurnEnd>> {
        let state = self.client.backend.entity(&self.entity).await?;
        let Some(state) = state.filter(|state| self.read(state).is_some()) else {
            return Ok(None);
        };
        let answer = match SavedState::from_text(&state) {
            Ok(SavedState::Current(state)) => state.result(&self.correlation_id).ok().flatten(),
            _ => None,
        };
        Ok(Some(TurnEnd {
            answer: answer.map(|answer| answer.digest()),
        }))
    }

    /// Waits for the end of the turn, as long as [`Polling`](super::Polling) says.
    ///
    /// There is always an answer. When it comes from this caller and not from the agent, its error has one of these codes:
    /// `response_timeout`, `state_read_error`, `response_projection_error` or `response_processing_error`. A timeout says nothing about
    /// the turn: it can still end, and a second call of this method can find its answer.
    ///
    /// A caller that drops the future does not stop the turn.
    pub async fn answer(&self) -> RunAnswer {
        let mut reads = 0;
        for pause in self.client.polling.pauses() {
            tokio::time::sleep(pause).await;
            reads += 1;
            match tokio::time::timeout(READ, self.look()).await {
                Ok(Ok(Some(answer))) => return answer,
                Ok(Ok(None)) => {}
                Ok(Err(error)) => {
                    tracing::warn!(kind = ?error.kind(), "the state of a durable agent cannot be read now");
                }
                Err(_) => tracing::warn!("the scheduler does not answer"),
            }
        }
        // Safe in a log: `reads` is a number.
        tracing::warn!(reads, turn = %self.correlation_id, "no answer of a durable agent in time");
        RunAnswer::of(timed_out(reads, self.now()))
    }

    fn now(&self) -> DateTime<Utc> {
        self.client.clock.wall().into()
    }

    fn read(&self, state: &str) -> Option<RunAnswer> {
        let unreadable = |code: &str, text: &str| {
            tracing::warn!(code, turn = %self.correlation_id, "a durable answer cannot be shown");
            let answer = unreadable(code, text, &self.correlation_id, self.now());
            Some(RunAnswer::of(answer))
        };
        // The errors of the reader can have parts of the state. They end here.
        let state = SavedState::from_text(state).ok().filter(is_known);
        let Some(state) = state else {
            return unreadable(
                "state_read_error",
                "Failed to read the stored agent response.",
            );
        };
        match self.find(&state) {
            Ok(None) => None,
            Ok(Some(answer)) => {
                let reads_text = matches!(state, SavedState::Legacy(_));
                let answer = answer.with_value(self.format.as_ref(), reads_text);
                answer.or_else(|| {
                    unreadable(
                        "response_processing_error",
                        "Failed to process the agent response.",
                    )
                })
            }
            Err(_) => unreadable(
                "response_projection_error",
                "Failed to project the stored agent response.",
            ),
        }
    }

    fn find(&self, state: &SavedState) -> Result<Option<RunAnswer>> {
        let id = self.correlation_id.as_str();
        let state = match state {
            SavedState::Legacy(state) => {
                let answer = state.response(id)?.map(RunAnswer::of);
                return Ok(answer.map(|answer| RunAnswer {
                    message_count: Some(state.message_count()),
                    ..answer
                }));
            }
            SavedState::Current(state) => state,
        };
        let Some(response) = state.response(id, self.now())? else {
            return Ok(None);
        };
        // An answer whose time is over can still be in the state. Its value is over, too.
        let is_over = response.additional_properties.get("durable_status")
            == Some(&Value::from("already_completed"));
        let stored = if is_over { None } else { state.result(id)? };
        let value = stored.as_ref().and_then(StoredResponse::value).cloned();
        Ok(Some(RunAnswer {
            response,
            value,
            message_count: Some(state.message_count()),
        }))
    }
}

/// A turn that ended.
pub(super) struct TurnEnd {
    /// The digest of the saved answer. `None`: the answer is not there any more, or cannot be read.
    pub(super) answer: Option<String>,
}

/// An old state can have an entry of a kind that nobody knows here. It could be the answer, so a caller must not wait for another one.
fn is_known(state: &SavedState) -> bool {
    match state {
        SavedState::Legacy(state) => state
            .entries()
            .all(|entry| entry.kind() != EntryKind::Unknown),
        SavedState::Current(_) => true,
    }
}

impl fmt::Debug for RunHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RunHandle")
            .field("address", &self.address)
            .field("correlation_id", &self.correlation_id)
            .finish_non_exhaustive()
    }
}

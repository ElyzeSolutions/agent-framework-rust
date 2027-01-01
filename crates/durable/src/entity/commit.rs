//! From the end of a run to the state.

use agent_framework_core::Session;
use std::collections::BTreeSet;

use agent_framework_core::types::{AgentResponse, Error, ErrorKind, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{HistoryMode, Settings};
use crate::history::{Kept, TurnEnd, save, session_json, take};
use crate::journal::Left;
use crate::request::DurableRunRequest;
use crate::state::{NewMessages, Outcome, SessionState, StoredResponse, outcome_of};
use crate::time;

/// Which messages of the request the model got.
#[derive(Debug, Serialize, Deserialize)]
pub(super) enum Arrived {
    /// An earlier worker sent them, and its notes do not say more.
    All,
    /// The ones with these numbers.
    Some(BTreeSet<usize>),
}

impl Arrived {
    /// What an earlier worker sent.
    pub(super) fn before(left: Option<&Left>) -> Self {
        match left {
            Some(left) if left.has_input => left.inputs.clone().map_or(Self::All, Self::Some),
            _ => Self::Some(BTreeSet::new()),
        }
    }

    /// With the messages that this worker sent.
    pub(super) fn and(mut self, more: BTreeSet<usize>) -> Self {
        if let Self::Some(numbers) = &mut self {
            numbers.extend(more);
        }
        self
    }

    fn has(&self, number: usize) -> bool {
        match self {
            Self::All => true,
            Self::Some(numbers) => numbers.contains(&number),
        }
    }
}

/// All that the state needs to know about a run. The journal keeps it before the commit, so a second commit needs no second run.
#[derive(Serialize, Deserialize)]
pub(super) struct Finished {
    /// The answer in its saved form.
    answer: Value,
    #[serde(with = "crate::time")]
    at: DateTime<Utc>,
    /// The session after the run. `None`: nobody knows it, so the saved one stays.
    session: Option<Session>,
    /// The answer has the messages of the run. `false`: the run failed, and the session can have a part of them.
    has_answer: bool,
    /// Which messages of the request the model got.
    arrived: Arrived,
}

impl Finished {
    pub(super) fn new(
        answer: StoredResponse,
        at: DateTime<Utc>,
        session: Option<Session>,
        has_answer: bool,
        arrived: Arrived,
    ) -> Self {
        Self {
            answer: Value::Object(answer.into_json()),
            at,
            session,
            has_answer,
            arrived,
        }
    }

    pub(super) fn to_json(&self) -> Result<Value> {
        serde_json::to_value(self).map_err(|_| {
            // The text of the error can have a part of the session.
            Error::new(
                ErrorKind::Storage,
                "The end of a turn cannot be written as JSON.",
            )
        })
    }

    pub(super) fn from_json(json: Value) -> Option<Self> {
        Self::deserialize(json).ok()
    }

    fn answer(&self) -> Result<StoredResponse> {
        let answer = self.answer.as_object().cloned().unwrap_or_default();
        StoredResponse::from_json(answer)
    }
}

/// The turn that a run belongs to.
#[derive(Clone, Copy)]
pub(super) struct Turn<'a> {
    pub(super) request: &'a DurableRunRequest,
    pub(super) new: &'a NewMessages,
}

impl Settings {
    /// Brings the end of a run into the state. The time for the answer starts `now`, because the run can be an old one that another
    /// worker finished.
    ///
    /// # Errors
    ///
    /// The state cannot have a value of the run. The caller drops the state then.
    pub(super) fn commit(
        &self,
        state: &mut SessionState,
        turn: Turn<'_>,
        end: &Finished,
        now: DateTime<Utc>,
    ) -> Result<()> {
        let id = turn.request.correlation_id.as_str();
        let stored = end.answer()?;
        let answer = stored.response()?;
        let is_good = outcome_of(&answer) == Some(Outcome::Succeeded);
        // The turn is done here, so a window that is too long must not lose it.
        let window = self.window.min(time::longest(now));
        state.record(id, &stored, window, now)?;
        match (&self.history, &end.session) {
            (HistoryMode::Session(key), Some(session)) => {
                let kept = keep_messages(state, session, key, &answer, id, end)?;
                let is_taken = |number| end.arrived.has(number) || kept.has_input(number);
                state.note(turn.new, is_taken)?;
                let session = session_json(session, key, state.session())?;
                state.set_session(session)?;
            }
            (HistoryMode::Session(_), None) => {}
            (HistoryMode::Replay, _) => {
                state.add_request(turn.request, turn.new, end.at)?;
                if is_good {
                    state.add_response(id, &answer, end.at)?;
                }
            }
        }
        Ok(())
    }
}

fn keep_messages(
    state: &mut SessionState,
    session: &Session,
    key: &str,
    answer: &AgentResponse,
    correlation_id: &str,
    end: &Finished,
) -> Result<Kept> {
    let Some(messages) = take(session, key)? else {
        return Ok(Kept::default());
    };
    let turn = TurnEnd {
        correlation_id,
        answer: end.has_answer.then_some(answer),
        now: end.at,
    };
    save(state, &messages, turn)
}

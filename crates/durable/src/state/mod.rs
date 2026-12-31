//! What the program saves for one conversation.
//!
//! The JSON is the one that Python and .NET share, version `2.0.0`. [`SessionState`] keeps it as it is, so a field of a newer
//! program is still there after a write. An older version is a [`LegacyState`]: it can be read and never written.
//!
//! A finished turn leaves two records. The *result* holds the answer for a limited time. The *receipt* is the proof that the turn must
//! not run again, and it stays much longer, see [`ProofLimit`].

mod canonical;
mod check;
mod delivery;
mod entry;
mod failure;
mod generation;
mod identity;
mod json;
mod legacy;
mod migration;
mod proofs;
mod shared;
mod stored;
mod transcript;

use std::fmt;
use std::sync::LazyLock;

use agent_framework_core::types::{AgentResponse, JsonMap, Result};
use chrono::{DateTime, Utc};
use serde_json::{Value, json};

use crate::invalid;

pub use canonical::snapshot_digest;
pub use delivery::Outcome;
pub use entry::{Entry, EntryKind};
pub use identity::message_identity;
pub use legacy::LegacyState;
pub use migration::{Migration, OldTurns};
pub use proofs::ProofLimit;
pub use shared::StoredResponse;
pub use stored::StoredMessage;
pub use transcript::NewMessages;

pub(crate) use canonical::{hex, is_digest, text_digest};
pub(crate) use check::{Instant, check_counter};
pub(crate) use delivery::outcome_of;
pub(crate) use identity::has_types;
pub(crate) use json::is_readable;
pub(crate) use shared::{has_profile, message_to_shared};
pub(crate) use transcript::{add_answer, core_message};

/// The version that this program writes.
pub const SCHEMA: &str = "2.0.0";

/// The name of the rules behind [`SCHEMA`].
const CONTRACT: &str = "dafx.agent-state";

const EXTENSIONS: &str = "extensionData";

/// The saved state of one conversation. It is always valid. `Debug` shows no text.
#[derive(Clone, PartialEq)]
pub struct SessionState(JsonMap);

impl Default for SessionState {
    fn default() -> Self {
        Self::new()
    }
}

impl SessionState {
    /// The state of a new conversation.
    #[must_use]
    pub fn new() -> Self {
        let data =
            json!({"conversationHistory": [], "terminalResults": {}, "completionReceipts": {}});
        Self(JsonMap::from_iter([
            ("schemaVersion".to_owned(), SCHEMA.into()),
            ("data".to_owned(), data),
        ]))
    }

    /// Takes the saved JSON of version `2.0.0`.
    ///
    /// # Errors
    ///
    /// A known field has a wrong value, or the state has another version.
    pub fn from_json(state: JsonMap) -> Result<Self> {
        delivery::check(&state)?;
        Ok(Self(state))
    }

    /// The saved JSON.
    #[must_use]
    pub fn json(&self) -> &JsonMap {
        &self.0
    }

    /// The saved JSON.
    #[must_use]
    pub fn into_json(self) -> JsonMap {
        self.0
    }

    /// How many entries the conversation has. A compaction is one, too.
    #[must_use]
    pub fn message_count(&self) -> usize {
        self.entries().count()
    }

    /// The conversation, from the oldest entry to the newest one.
    pub fn entries(&self) -> impl DoubleEndedIterator<Item = Entry<'_>> {
        entry::entries(&self.0)
    }

    /// The answer of a finished turn at this time. `None`: the turn did not finish.
    ///
    /// When the answer is not there any more, the result says so and names the outcome: `durable_status` is
    /// `already_completed`, and `durable_outcome` is `succeeded` or `failed`.
    ///
    /// # Errors
    ///
    /// The id is not valid, or this program cannot read the answer.
    pub fn response(
        &self,
        correlation_id: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<AgentResponse>> {
        delivery::lookup(&self.0, correlation_id, now)
    }

    /// The saved answer of a turn, with its structured value. `None`: there is no answer, or it is not there any more.
    ///
    /// # Errors
    ///
    /// The answer is not valid.
    pub fn result(&self, correlation_id: &str) -> Result<Option<StoredResponse>> {
        delivery::result(&self.0, correlation_id)
    }

    /// How a turn ended. `None`: it did not finish.
    #[must_use]
    pub fn outcome(&self, correlation_id: &str) -> Option<Outcome> {
        delivery::outcome(&self.0, correlation_id)
    }

    /// Notes that a turn finished. The answer can be read until `window` is over. `false`: the turn is known, and nothing changes.
    ///
    /// # Errors
    ///
    /// The answer is only a message about another answer, the id is not valid, or `window` is zero or too long.
    pub fn record(
        &mut self,
        correlation_id: &str,
        response: &StoredResponse,
        window: std::time::Duration,
        now: DateTime<Utc>,
    ) -> Result<bool> {
        delivery::record(&mut self.0, correlation_id, response, window, now)
    }

    /// Removes the answers whose time is over, and tells how many. Their receipts stay.
    ///
    /// # Errors
    ///
    /// A time in the state is not valid.
    pub fn expire(&mut self, now: DateTime<Utc>) -> Result<usize> {
        delivery::expire(&mut self.0, now)
    }

    /// The next time after `now` when the time of an answer is over.
    pub(crate) fn next_end(&self, now: DateTime<Utc>) -> Result<Option<DateTime<Utc>>> {
        delivery::next_end(&self.0, now)
    }

    /// A value that a program keeps beside the data.
    pub(crate) fn extension(&self, name: &str) -> Option<&Value> {
        self.0.get(EXTENSIONS)?.get(name)
    }

    pub(crate) fn set_extension(&mut self, name: &str, value: Value) -> Result<()> {
        let extensions = self.0.entry(EXTENSIONS).or_insert_with(|| json!({}));
        let extensions = extensions.as_object_mut();
        let extensions =
            extensions.ok_or_else(|| invalid("state.extensionData must be a JSON object."))?;
        extensions.insert(name.to_owned(), value);
        Ok(())
    }

    /// Checks that this state can take the place of an older one: each finished turn is still there, and only an answer whose time
    /// is over is gone. A proof can be gone too when the state says so, see [`ProofLimit`].
    ///
    /// # Errors
    ///
    /// A finished turn is missing or has another content.
    pub fn check_follows(&self, old: &Self, now: DateTime<Utc>) -> Result<()> {
        check::check_transition(&old.0, &self.0, now)
    }

    pub(crate) fn data(&self) -> &JsonMap {
        data(&self.0)
    }

    /// The conversation as it is saved.
    pub(crate) fn history(&self) -> &[Value] {
        let history = self.data().get("conversationHistory");
        history.and_then(Value::as_array).map_or(&[], Vec::as_slice)
    }

    /// Changes the data. The change stays only when the new state is valid.
    pub(crate) fn change(&mut self, change: impl FnOnce(&mut JsonMap) -> Result<()>) -> Result<()> {
        let mut new = self.0.clone();
        change(data_mut(&mut new)?)?;
        delivery::check(&new)?;
        self.0 = new;
        Ok(())
    }

    /// Notes the rules that this program followed, so that a program with other rules leaves the state alone.
    pub(crate) fn stamp(&mut self) {
        let mark = json!({"contract": CONTRACT, "version": SCHEMA});
        self.0.insert("dafxSchema".to_owned(), mark);
    }

    /// The saved session of the framework.
    #[must_use]
    pub fn session(&self) -> Option<&JsonMap> {
        self.data().get("session").and_then(Value::as_object)
    }

    /// Removes the conversation and the session. The finished turns stay known, and so do the messages that the agent took.
    ///
    /// # Errors
    ///
    /// The rest of the state is not valid without them.
    pub fn clear(&mut self) -> Result<()> {
        self.change(|data| {
            data.insert("conversationHistory".to_owned(), json!([]));
            data.remove("session");
            Ok(())
        })
    }

    /// Saves the session of the framework.
    ///
    /// # Errors
    ///
    /// The state does not allow the value.
    pub fn set_session(&mut self, session: JsonMap) -> Result<()> {
        self.change(|data| {
            data.insert("session".to_owned(), session.into());
            Ok(())
        })
    }
}

impl fmt::Debug for SessionState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let count = |name: &str| {
            let part = self.data().get(name).and_then(Value::as_object);
            part.map_or(0, JsonMap::len)
        };
        f.debug_struct("SessionState")
            .field("entries", &self.message_count())
            .field("results", &count("terminalResults"))
            .field("receipts", &count("completionReceipts"))
            .finish_non_exhaustive()
    }
}

/// A state of any version that this program can read.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum SavedState {
    /// The version that this program writes.
    Current(SessionState),
    /// An older version. It is only for reading.
    Legacy(LegacyState),
}

impl SavedState {
    /// Reads a saved state. An empty object is the state of a new conversation.
    ///
    /// # Errors
    ///
    /// The JSON is no state, or its version is missing or unknown. The state of an unknown version is never replaced by an empty one.
    pub fn from_json(state: Value) -> Result<Self> {
        let Value::Object(state) = state else {
            return Err(invalid("The durable agent state must be a JSON object."));
        };
        if state.is_empty() {
            return Ok(Self::Current(SessionState::new()));
        }
        let version = state.get("schemaVersion").and_then(Value::as_str);
        match version {
            Some(SCHEMA) => SessionState::from_json(state).map(Self::Current),
            Some(version) if check::VERSIONS.contains(&version) => {
                LegacyState::from_json(state).map(Self::Legacy)
            }
            _ => Err(invalid(
                "The durable agent state schemaVersion is missing or unsupported. The state was not changed.",
            )),
        }
    }

    /// Reads a saved state from its text.
    ///
    /// # Errors
    ///
    /// The text is not JSON, or [`Self::from_json`] refuses it.
    pub fn from_text(text: &str) -> Result<Self> {
        // The error of the reader can have a part of the text, so it goes away here.
        let state = serde_json::from_str(text)
            .map_err(|_| invalid("The durable agent state is not valid JSON."))?;
        Self::from_json(state)
    }

    /// The version of the saved JSON.
    #[must_use]
    pub fn schema_version(&self) -> &str {
        match self {
            Self::Current(_) => SCHEMA,
            Self::Legacy(state) => state.schema_version(),
        }
    }

    /// The saved JSON.
    #[must_use]
    pub fn json(&self) -> &JsonMap {
        match self {
            Self::Current(state) => state.json(),
            Self::Legacy(state) => state.json(),
        }
    }

    /// The state for a write.
    ///
    /// # Errors
    ///
    /// The state has an older version. It is not changed, because an old program can still use it.
    pub fn writable(self) -> Result<SessionState> {
        match self {
            Self::Current(state) => Ok(state),
            Self::Legacy(_) => Err(invalid(
                "Legacy state is read-only in this runtime. Keep it on its original deployment or migrate it into a new entity.",
            )),
        }
    }
}

/// The data of a state that passed the check.
fn data(state: &JsonMap) -> &JsonMap {
    static EMPTY: LazyLock<JsonMap> = LazyLock::new(JsonMap::new);
    state
        .get("data")
        .and_then(Value::as_object)
        .unwrap_or(&EMPTY)
}

fn data_mut(state: &mut JsonMap) -> Result<&mut JsonMap> {
    (state.get_mut("data").and_then(Value::as_object_mut))
        .ok_or_else(|| invalid("state.data must be a JSON object."))
}

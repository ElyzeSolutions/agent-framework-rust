//! The text of a note.

use std::collections::BTreeSet;
use std::fmt;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use agent_framework_core::types::{Error, ErrorKind, Result};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

/// The version of the text. A program reads its own version only: a turn that another version left cannot go on.
const VERSION: u64 = 1;

/// How far a turn is.
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Record {
    version: u64,
    /// 1 for the first worker, 2 for the next one.
    pub(super) attempt: u32,
    /// The number of all starts, also of the ones that ended in order and do not count as an attempt.
    #[serde(default)]
    pub(super) starts: u64,
    /// The worker that has the right to write. Empty: nobody works on the turn.
    pub(super) owner: String,
    /// The end of its right, in milliseconds since 1970.
    until: u64,
    /// The session with the results of the finished tools and the names of the started ones.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) session: Option<Value>,
    /// The model answered in this turn, so a service that keeps the conversation has the input.
    #[serde(default)]
    pub(super) is_input_sent: bool,
    /// The numbers of the input messages in the conversation that the service keeps with this session. `None`: nobody counted them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) inputs: Option<BTreeSet<usize>>,
    /// The finished answer. It can be null.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) answer: Option<Value>,
}

/// Serde reads a null as `None`, and then a finished turn would run again.
fn present<'de, D: Deserializer<'de>>(answer: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(answer).map(Some)
}

impl Default for Record {
    fn default() -> Self {
        Self {
            version: VERSION,
            attempt: 0,
            starts: 0,
            owner: String::new(),
            until: 0,
            session: None,
            is_input_sent: false,
            inputs: None,
            answer: None,
        }
    }
}

/// Session and answer are private.
impl fmt::Debug for Record {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Record")
            .field("attempt", &self.attempt)
            .field("owner", &self.owner)
            .field("is_finished", &self.answer.is_some())
            .finish_non_exhaustive()
    }
}

impl Record {
    /// `None`: another version, or no record at all.
    pub(super) fn read(text: &str) -> Option<Self> {
        let record: Self = serde_json::from_str(text).ok()?;
        (record.version == VERSION).then_some(record)
    }

    pub(super) fn write(&self) -> Result<String> {
        serde_json::to_string(self).map_err(|_| {
            Error::new(
                ErrorKind::Storage,
                "The notes about a turn cannot be written as JSON.",
            )
        })
    }

    /// The end of the right of the worker that has it.
    pub(super) fn right_ends(&self) -> Option<SystemTime> {
        (!self.owner.is_empty()).then(|| UNIX_EPOCH + Duration::from_millis(self.until))
    }

    /// The same turn for a new worker.
    pub(super) fn next_attempt(self) -> Self {
        Self {
            attempt: self.attempt.saturating_add(1),
            starts: self.starts.saturating_add(1),
            owner: uuid::Uuid::new_v4().simple().to_string(),
            ..self
        }
    }

    pub(super) fn set_right(&mut self, end: SystemTime) {
        let time = end.duration_since(UNIX_EPOCH).unwrap_or_default();
        self.until = u64::try_from(time.as_millis()).unwrap_or(u64::MAX);
    }
}

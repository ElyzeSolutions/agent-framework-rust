//! Keeps the saved state of a conversation below the size that a backend can take.
//!
//! There are two ways, and the program chooses each one by itself:
//!
//! - [`RetentionMode::FollowCompaction`]: what compaction hid from the model goes out of the store too.
//! - [`StateBudget`]: when the state comes near to the limit, the oldest messages go, also when the model still saw them.
//!
//! Both are off at first, because a deleted message does not come back. Nothing may cut a group: a call and its results stay or go
//! together. Instructions, open calls and the newest turn always stay. A removal leaves a record in the state.

mod candidates;
mod groups;
mod plan;
mod prune;
mod record;
mod remove;
mod watch;

use std::error::Error as StdError;
use std::fmt;

use agent_framework_core::telemetry::Telemetry;
use agent_framework_core::types::{Error, ErrorKind, Result};
use chrono::{DateTime, Utc};
use serde_json::Value;

pub(crate) use groups::calls;
pub(crate) use watch::{End, Watch};
use watch::{Finding, Mechanism};

use crate::invalid;
use crate::state::SessionState;

/// The most bytes that the scheduler takes for one entity.
pub const SCHEDULER_STATE_LIMIT: u64 = 1_048_576;

/// The part of the budget at which the removal starts.
pub const HIGH_WATERMARK: f64 = 0.85;

/// The part of the budget that is left after it. The gap is why it does not run in each turn.
pub const LOW_WATERMARK: f64 = 0.70;

/// The place of a message: its entry, and its number in the entry.
pub(crate) type Place = (usize, usize);

/// What happens to a message that compaction hid from the model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum RetentionMode {
    /// It stays in the store.
    #[default]
    KeepAll,
    /// It goes, when its whole group is hidden.
    FollowCompaction,
}

/// How large the saved state may get.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum StateBudget {
    /// Nothing is removed. A state above the limit of the backend cannot be saved, and the turn fails.
    #[default]
    Off,
    /// The limit of the backend.
    BackendLimit,
    /// This number of bytes.
    Bytes(u64),
}

/// The rules for the size of a saved state.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct Retention {
    /// Hidden messages.
    pub mode: RetentionMode,
    /// The limit.
    pub budget: StateBudget,
    /// The part of the budget at which the removal starts: above `low`, and 1 at most.
    pub high: f64,
    /// The part of the budget that is left after it: above 0.
    pub low: f64,
}

impl Default for Retention {
    fn default() -> Self {
        Self {
            mode: RetentionMode::default(),
            budget: StateBudget::default(),
            high: HIGH_WATERMARK,
            low: LOW_WATERMARK,
        }
    }
}

impl Retention {
    /// Rules that remove nothing.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets what happens to hidden messages.
    #[must_use]
    pub fn with_mode(mut self, mode: RetentionMode) -> Self {
        self.mode = mode;
        self
    }

    /// Sets the limit.
    #[must_use]
    pub fn with_budget(mut self, budget: StateBudget) -> Self {
        self.budget = budget;
        self
    }

    /// Sets where the removal starts and where it ends, as parts of the budget.
    #[must_use]
    pub fn with_watermarks(mut self, high: f64, low: f64) -> Self {
        (self.high, self.low) = (high, low);
        self
    }

    /// Checks the rules.
    ///
    /// # Errors
    ///
    /// The budget is zero, or the watermarks are not `0 < low < high <= 1`.
    pub fn check(&self) -> Result<()> {
        if self.budget == StateBudget::Bytes(0) {
            return Err(invalid("max_state_bytes must be a positive integer."));
        }
        let is_part = |part: f64| part > 0.0 && part <= 1.0;
        for (name, part) in [("high_watermark", self.high), ("low_watermark", self.low)] {
            if !is_part(part) {
                return Err(invalid(format!(
                    "{name} must be a finite number in (0, 1]."
                )));
            }
        }
        if self.low >= self.high {
            return Err(invalid(
                "The watermarks must satisfy 0 < low_watermark < high_watermark <= 1.",
            ));
        }
        Ok(())
    }

    /// The limit in bytes for a backend. `None`: there is no limit.
    #[must_use]
    pub fn max_bytes(&self, backend_limit: u64) -> Option<u64> {
        match self.budget {
            StateBudget::Off => None,
            StateBudget::BackendLimit => Some(backend_limit),
            StateBudget::Bytes(bytes) => Some(bytes),
        }
    }

    /// Removes what the rules say. `turn` is the running turn: what compaction hid in it stays.
    ///
    /// # Errors
    ///
    /// The rules are not valid, or what must stay is too large: a [`StateCapacityError`] is the source of the error then. The state
    /// does not change.
    pub fn enforce(
        &self,
        state: &mut SessionState,
        backend_limit: u64,
        turn: Option<&str>,
        now: DateTime<Utc>,
    ) -> Result<Removed> {
        self.enforce_in(Telemetry::process(), state, backend_limit, turn, now)
    }

    /// The same, and the numbers go to the sink of this telemetry. Their names are in
    /// [`metrics::retention`](agent_framework_core::telemetry::metrics::retention).
    ///
    /// # Errors
    ///
    /// As for [`enforce`](Self::enforce).
    pub fn enforce_in(
        &self,
        telemetry: &Telemetry,
        state: &mut SessionState,
        backend_limit: u64,
        turn: Option<&str>,
        now: DateTime<Utc>,
    ) -> Result<Removed> {
        let mut watch = Watch::new(telemetry);
        self.enforce_watched(&mut watch, state, backend_limit, turn, now)
    }

    pub(crate) fn enforce_watched(
        &self,
        watch: &mut Watch,
        state: &mut SessionState,
        backend_limit: u64,
        turn: Option<&str>,
        now: DateTime<Utc>,
    ) -> Result<Removed> {
        self.check()?;
        let mut new = state.clone();
        let mut removed = Removed::default();
        if self.mode == RetentionMode::FollowCompaction {
            let pruned = prune::prune(&mut new, turn, now)?;
            if let Some(gone) = pruned {
                removed.hidden = gone.messages;
                let is_staged = gone.messages > 0;
                let sizes = (is_staged && watch.is_on())
                    .then(|| {
                        Ok::<_, Error>((remove::size(state.json())?, remove::size(new.json())?))
                    })
                    .transpose()?;
                let finding = if is_staged {
                    Finding::Staged
                } else {
                    Finding::Protected
                };
                watch.record(Mechanism::Eager, finding, sizes, None, gone);
            }
        }
        if let Some(bytes) = self.max_bytes(backend_limit) {
            let marks = (self.high, self.low);
            removed.oldest = plan::enforce(&mut new, bytes, marks, now, watch)?;
        }
        if removed != Removed::default() {
            *state = new;
        }
        Ok(removed)
    }
}

/// How many messages went out of a saved state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct Removed {
    /// The ones that compaction hid.
    pub hidden: usize,
    /// The oldest ones, because the state was too large.
    pub oldest: usize,
}

/// The state is too large, and nothing that may go is left.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct StateCapacityError {
    /// The size of the state.
    pub size: u64,
    /// The budget.
    pub budget: u64,
    /// The size of the part that must stay.
    pub floor: u64,
    /// The size that was asked for.
    pub target: u64,
}

impl StateCapacityError {
    /// Refuses a state above the budget when nothing in it may go.
    pub(crate) fn check(state: &SessionState, budget: u64) -> Result<()> {
        let text = Value::Object(state.json().clone()).to_string();
        let size = u64::try_from(text.len()).unwrap_or(u64::MAX);
        if size <= budget {
            return Ok(());
        }
        Err(Self {
            size,
            budget,
            floor: size,
            target: budget,
        }
        .into())
    }

    /// Finds it behind an error of the framework.
    #[must_use]
    pub fn of(error: &Error) -> Option<&Self> {
        let mut source = error.source();
        while let Some(error) = source {
            if let Some(found) = error.downcast_ref() {
                return Some(found);
            }
            source = error.source();
        }
        None
    }
}

impl fmt::Display for StateCapacityError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self {
            size,
            budget,
            floor,
            target,
        } = self;
        write!(
            f,
            "Durable state capacity cannot meet the {target}-byte capacity target: serialized size is {size} bytes, budget is \
             {budget} bytes, and the protected floor is {floor} bytes. No transcript changes were applied."
        )
    }
}

impl StdError for StateCapacityError {}

impl From<StateCapacityError> for Error {
    fn from(error: StateCapacityError) -> Self {
        Self::new(ErrorKind::InvalidValue, error.to_string()).with_source(error)
    }
}

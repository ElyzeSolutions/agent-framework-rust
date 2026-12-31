//! Between the worker that writes and the programs that read.

use std::fmt;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{AgentResponseUpdate, Result};
use serde::{Deserialize, Serialize};

use crate::journal::TurnKey;

/// Events with their cursors. A cursor is a text of the store, for a reader that comes back.
pub type LivePage = Vec<(String, LiveEvent)>;

/// Brings the parts of an answer to other programs while the agent writes them, and the wish to stop back to the worker.
///
/// It decides nothing: the answer in the state counts. When an event is lost, the reader sees it, or gets the answer as a whole.
/// The worker waits only a short time for a slow store. The events have the text of the conversation, so the store is as private
/// as the conversation. The program checks who may read a turn or stop it.
///
/// [`MemoryLive`](super::MemoryLive) is for one process. A store for many of them, for example a stream of Redis, needs only these
/// four methods. The store can remove a turn some time after its last event.
pub trait LiveChannel: Send + Sync {
    /// Adds events at the end, in this order.
    fn push<'a>(&'a self, turn: &'a TurnKey, events: Vec<LiveEvent>) -> BoxFuture<'a, Result<()>>;

    /// The events after this cursor, or from the start. Without a new event it can wait a moment, and then gives an empty page.
    ///
    /// When events between the cursor and the first one are gone, the page begins with [`LiveKind::Missing`] of the run of the first one.
    /// An error of the kind
    /// `InvalidValue` says that the text is no cursor.
    fn read<'a>(
        &'a self,
        turn: &'a TurnKey,
        after: Option<&'a str>,
    ) -> BoxFuture<'a, Result<LivePage>>;

    /// Asks the worker to stop a turn. It can come before the turn starts, and more than once.
    fn stop<'a>(&'a self, turn: &'a TurnKey) -> BoxFuture<'a, Result<()>>;

    /// Whether somebody asked for the stop. The worker looks two times in a second.
    fn is_stopped<'a>(&'a self, turn: &'a TurnKey) -> BoxFuture<'a, Result<bool>>;
}

/// One event of a turn.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[non_exhaustive]
pub struct LiveEvent {
    /// The run that wrote it. After a stop of the worker the next run of the turn has another one.
    pub run: String,
    /// The later run of a turn has the higher number. A late event of an older run can come after the first ones of the new run.
    #[serde(default)]
    pub order: u64,
    /// With [`LiveKind::Ended`]: the digest of the answer that the run gave. Two workers can come to the end of one turn, and only the
    /// answer of one is saved. A reader takes the end that belongs to it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<String>,
    /// What happened.
    #[serde(flatten)]
    pub kind: LiveKind,
}

impl LiveEvent {
    /// An event of this run.
    pub fn new(run: impl Into<String>, kind: LiveKind) -> Self {
        Self {
            run: run.into(),
            order: 0,
            answer: None,
            kind,
        }
    }

    /// Says which answer the run gave.
    #[must_use]
    pub fn with_answer(mut self, digest: impl Into<String>) -> Self {
        self.answer = Some(digest.into());
        self
    }

    /// Sets the place of the run among the runs of its turn.
    #[must_use]
    pub fn with_order(mut self, order: u64) -> Self {
        self.order = order;
        self
    }
}

/// What happened in a turn.
#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "kind", content = "update", rename_all = "snake_case")]
#[non_exhaustive]
pub enum LiveKind {
    /// The agent starts. When it comes a second time, a worker stopped in the middle: a reader throws away what it has.
    Started,
    /// A part of the answer.
    Update(Box<AgentResponseUpdate>),
    /// Some events are lost.
    Missing,
    /// The agent is done. The worker writes it into the channel before the scheduler has the state, and
    /// [`RunHandle::updates`](crate::RunHandle::updates) gives it when the answer of this run is saved.
    Ended,
}

/// The text is private.
impl fmt::Debug for LiveKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Started => "Started",
            Self::Update(_) => "Update",
            Self::Missing => "Missing",
            Self::Ended => "Ended",
        })
    }
}

//! A run: its limits, its model calls, and what is left when it fails.

use std::num::NonZeroU32;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use agent_framework_types::{Message, Result, UsageDetails};

use crate::{BoxFuture, Session, StopToken, Values};

/// Why a model call is the last one and has no tools.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum FinalReason {
    /// The limit of model calls.
    ModelCalls,
    /// The limit of tool calls.
    ToolCalls,
    /// The time limit.
    Time,
    /// Too many batches in a row with an error.
    Errors,
    /// A tool or a middleware asked for the answer.
    Requested,
}

/// Why the run calls the model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum CallPurpose {
    /// A normal turn.
    #[default]
    Turn,
    /// The last call after a limit. The model cannot use a tool.
    Final(FinalReason),
    /// The service must get the results of tools before the run ends. The caller never sees the text of this answer.
    Settlement,
}

/// Facts about one model call.
#[derive(Debug, Clone, Default)]
pub struct ModelCallInfo {
    /// The id of the run.
    pub run_id: Arc<str>,
    /// 1, 2, 3 ... in the run.
    pub index: u32,
    /// Why the run calls the model.
    pub purpose: CallPurpose,
    /// The time when the run must end. The call that writes the last answer after a limit has none.
    pub deadline: Option<Instant>,
    /// Values of the program. The transport gets the Rust values.
    pub values: Values,
    /// Stops the run in order.
    pub stop: StopToken,
}

/// Lets a tool or a middleware steer the run. All copies steer the same run.
#[derive(Debug, Clone, Default)]
pub struct RunControl(Arc<Mutex<Steering>>);

#[derive(Debug, Default)]
struct Steering {
    answer_now: Option<FinalReason>,
    is_ending: bool,
}

impl RunControl {
    /// Asks for the answer now: the next model call is the last one and has no tools.
    pub fn answer_now(&self) {
        let mut steering = self.steering();
        steering.answer_now.get_or_insert(FinalReason::Requested);
    }

    /// The reason, when somebody asked for the answer.
    #[must_use]
    pub fn requested(&self) -> Option<FinalReason> {
        self.steering().answer_now
    }

    /// Says that a call of this batch ended the run. The loop does it when a tool or a middleware gives
    /// [`ToolError::EndRun`](crate::ToolError::EndRun).
    pub fn mark_ending(&self) {
        self.steering().is_ending = true;
    }

    /// True when the run ends after this batch. A tool that starts now can leave out work that nobody will use.
    #[must_use]
    pub fn is_ending(&self) -> bool {
        self.steering().is_ending
    }

    fn steering(&self) -> MutexGuard<'_, Steering> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// What a run had made before it failed. It is a detail of the error: `error.detail::<PartialRun>()`.
#[derive(Debug, Clone, Default)]
pub struct PartialRun {
    /// The messages of this run: calls, results and texts, in order. Each call has a result.
    pub messages: Vec<Message>,
    /// The tokens of all model calls so far.
    pub usage: Option<UsageDetails>,
    /// How many times the run called the model.
    pub model_calls: u32,
    /// The text of the model call that failed, as far as it came. It is not in `messages`.
    pub open_text: Option<String>,
}

/// Messages that arrive while a run works. The run takes them before its next model call.
pub trait MessageSource: Send + Sync {
    /// All messages that wait, each with an id. A message can come again until it is acknowledged.
    fn receive(&self) -> BoxFuture<'_, Result<Vec<(String, Message)>>>;

    /// The run took these messages. It says so before the model call that has them.
    fn acknowledge<'a>(&'a self, ids: &'a [String]) -> BoxFuture<'a, Result<()>>;

    /// Ends when a message waits, so a part that would wait longer can go on at once. Without its own version it never ends.
    fn arrived(&self) -> BoxFuture<'_, ()> {
        Box::pin(std::future::pending())
    }

    /// The session that the messages come from. A run without a session of its own keeps there what it took, until an answer has it. So a
    /// dropped run loses no message. Without its own version, the source has no session.
    fn session(&self) -> Option<&Session> {
        None
    }

    /// Closes the source, because the run has its answer. The answer `false` means that a message came in between: the run goes on.
    fn close(&self) -> BoxFuture<'_, Result<bool>>;
}

/// Limits of a run, and what happens at them.
///
/// At a limit the run does not fail: the model gets one last call without tools, so the person gets an answer.
///
/// ```
/// use agent_framework_core::RunLimits;
///
/// let limits = RunLimits::default().with_model_calls(10);
/// # assert_eq!((limits.model_calls, limits.failed_batches), (10, 3));
/// ```
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct RunLimits {
    /// The most model calls that can use tools.
    pub model_calls: u32,
    /// The most tool calls. `None` is no limit.
    pub tool_calls: Option<NonZeroU32>,
    /// `false`, as in the Python version: the run looks at the limit of tool calls after each batch, so the last batch can pass it.
    /// `true`: no call passes it. The calls of a batch get their places in the order of the model, and a call without a place gets a
    /// result that says so.
    pub is_exact: bool,
    /// The longest time.
    pub time: Option<Duration>,
    /// The most batches in a row with an error.
    pub failed_batches: u32,
}

impl Default for RunLimits {
    fn default() -> Self {
        Self {
            model_calls: 40,
            tool_calls: None,
            is_exact: false,
            time: None,
            failed_batches: 3,
        }
    }
}

impl RunLimits {
    /// Sets the most model calls that can use tools.
    #[must_use]
    pub fn with_model_calls(mut self, limit: u32) -> Self {
        self.model_calls = limit;
        self
    }

    /// Sets the most tool calls. The last batch can pass this limit, see [`exact`](Self::exact).
    #[must_use]
    pub fn with_tool_calls(mut self, limit: NonZeroU32) -> Self {
        self.tool_calls = Some(limit);
        self
    }

    /// No call passes the limit of tool calls.
    #[must_use]
    pub fn exact(mut self) -> Self {
        self.is_exact = true;
        self
    }

    /// Sets the longest time.
    #[must_use]
    pub fn with_time(mut self, limit: Duration) -> Self {
        self.time = Some(limit);
        self
    }

    /// Sets the most batches in a row with an error.
    #[must_use]
    pub fn with_failed_batches(mut self, limit: u32) -> Self {
        self.failed_batches = limit;
        self
    }
}

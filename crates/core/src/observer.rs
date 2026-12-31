//! What happens in a run, live.

use std::time::{Duration, Instant};

use agent_framework_types::{Error, FinishReason, UsageDetails};

use crate::{BoxFuture, CallPurpose};

/// How a tool call ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ToolStatus {
    /// The tool gave a result.
    Completed,
    /// The tool or a middleware around it failed. The model gets a text about it.
    Failed,
    /// The arguments were wrong. The tool did not run.
    BadArguments,
    /// A limit, or no tool with this name. The tool did not run.
    Refused,
    /// The tool needs an answer of a person.
    NeedsInput,
    /// Somebody stopped the run while the tool worked. Nobody knows whether it had an effect.
    Uncertain,
}

/// A part of the start of a request. A service keeps the start in its cache as long as it stays the same.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PrefixPart {
    /// The instructions.
    Instructions,
    /// The tools.
    Tools,
    /// Messages that an earlier request had.
    Messages,
}

/// One thing that happened. It has no text of a person, a model or a tool: read these from the stream.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum RunEvent {
    /// A model call starts.
    #[non_exhaustive]
    ModelCallStarted {
        /// 1, 2, 3 ... in the run.
        index: u32,
        /// Why the run calls the model.
        purpose: CallPurpose,
    },
    /// The call is over: the answer of the model is complete, or the call failed. None of the tools that the model called has started.
    #[non_exhaustive]
    ModelCallEnded {
        /// The number of the call.
        index: u32,
        /// The answer is complete. This is also so when middleware failed after the answer of the service.
        is_answered: bool,
        /// The id of the conversation at the service after this answer.
        conversation_id: Option<String>,
        /// Why the model stopped.
        finish_reason: Option<FinishReason>,
        /// The tokens of this call.
        usage: Option<UsageDetails>,
        /// The framework ids of the calls that run next.
        calls: Vec<String>,
        /// The time of the call.
        duration: Duration,
        /// The time to the first part of the answer.
        first_output: Option<Duration>,
        /// The time to the first text of the answer.
        first_text: Option<Duration>,
        /// The longest time between two parts of the answer.
        longest_silence: Option<Duration>,
        /// How many times the request went out. More than 1: the service refused the first ones.
        attempts: u32,
    },
    /// The service refused a request, and the next try waits.
    #[non_exhaustive]
    Waiting {
        /// The time of the next try.
        until: Instant,
    },
    /// A request starts in another way than the one before it, so the service cannot use its cache for the rest.
    #[non_exhaustive]
    PrefixChanged {
        /// The first part that is different.
        part: PrefixPart,
    },
    /// A tool starts. The run waits for the observer before the tool runs.
    #[non_exhaustive]
    ToolStarted {
        /// The framework id of the call. It is unique in the conversation.
        id: String,
        /// The id of the provider. It can repeat.
        call_id: String,
        /// The name of the tool.
        name: String,
    },
    /// A tool ended. Each `ToolStarted` has exactly one.
    #[non_exhaustive]
    ToolEnded {
        /// The framework id of the call.
        id: String,
        /// How it ended.
        status: ToolStatus,
        /// The time of the call.
        duration: Duration,
    },
    /// The run took late messages from its source.
    #[non_exhaustive]
    MessagesTaken {
        /// Their ids.
        ids: Vec<String>,
    },
    /// Compaction of a request starts.
    #[non_exhaustive]
    CompactionStarted {
        /// The name of the strategy.
        strategy: String,
    },
    /// Compaction of a request ended. Each `CompactionStarted` has exactly one, also when nothing changed.
    #[non_exhaustive]
    CompactionEnded {
        /// The tokens before.
        before: u64,
        /// The tokens after.
        after: u64,
    },
    /// The state of the session changed. A program that saves during a run does it now.
    SessionChanged,
}

/// Makes events. A new field gets its usual value here, so the code that makes an event stays as it is.
impl RunEvent {
    /// A model call starts.
    #[must_use]
    pub fn model_call_started(index: u32, purpose: CallPurpose) -> Self {
        Self::ModelCallStarted { index, purpose }
    }

    /// A model call ended after one request. All other facts are missing: write them into the fields of the event.
    #[must_use]
    pub fn model_call_ended(index: u32, duration: Duration) -> Self {
        Self::ModelCallEnded {
            index,
            is_answered: false,
            conversation_id: None,
            finish_reason: None,
            usage: None,
            calls: Vec::new(),
            duration,
            first_output: None,
            first_text: None,
            longest_silence: None,
            attempts: 1,
        }
    }

    /// The next try waits until this time.
    #[must_use]
    pub fn waiting(until: Instant) -> Self {
        Self::Waiting { until }
    }

    /// A request starts in another way than the one before it.
    #[must_use]
    pub fn prefix_changed(part: PrefixPart) -> Self {
        Self::PrefixChanged { part }
    }

    /// A tool starts.
    pub fn tool_started(
        id: impl Into<String>,
        call_id: impl Into<String>,
        name: impl Into<String>,
    ) -> Self {
        Self::ToolStarted {
            id: id.into(),
            call_id: call_id.into(),
            name: name.into(),
        }
    }

    /// A tool ended.
    pub fn tool_ended(id: impl Into<String>, status: ToolStatus, duration: Duration) -> Self {
        Self::ToolEnded {
            id: id.into(),
            status,
            duration,
        }
    }

    /// The run took these late messages.
    #[must_use]
    pub fn messages_taken(ids: Vec<String>) -> Self {
        Self::MessagesTaken { ids }
    }

    /// Compaction with this strategy starts.
    pub fn compaction_started(strategy: impl Into<String>) -> Self {
        Self::CompactionStarted {
            strategy: strategy.into(),
        }
    }

    /// Compaction ended with these tokens before and after.
    #[must_use]
    pub fn compaction_ended(before: u64, after: u64) -> Self {
        Self::CompactionEnded { before, after }
    }
}

/// What the run does after an event.
#[derive(Debug)]
pub enum Verdict {
    /// It goes on.
    Continue,
    /// It ends at once with this error: no tool and no model call starts any more.
    Stop(Error),
}

/// Sees the events of a run and can stop it. The run waits for each answer.
pub trait RunObserver: Send + Sync {
    /// Takes one event.
    fn event<'a>(&'a self, event: &'a RunEvent) -> BoxFuture<'a, Verdict>;
}

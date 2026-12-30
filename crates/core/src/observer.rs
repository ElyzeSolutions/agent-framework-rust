//! What happens in a run, live.

use std::time::Duration;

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

/// One thing that happened. It has no text of a person, a model or a tool: read these from the stream.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum RunEvent {
    /// A model call starts.
    ModelCallStarted {
        /// 1, 2, 3 ... in the run.
        index: u32,
        /// Why the run calls the model.
        purpose: CallPurpose,
    },
    /// The answer of the model is complete. None of its calls has started.
    ModelCallEnded {
        /// The number of the call.
        index: u32,
        /// Why the model stopped.
        finish_reason: Option<FinishReason>,
        /// The tokens of this call.
        usage: Option<UsageDetails>,
        /// The framework ids of the calls that run next.
        calls: Vec<String>,
        /// The time of the call.
        duration: Duration,
    },
    /// A tool starts. The run waits for the observer before the tool runs.
    ToolStarted {
        /// The framework id of the call. It is unique in the conversation.
        id: String,
        /// The id of the provider. It can repeat.
        call_id: String,
        /// The name of the tool.
        name: String,
    },
    /// A tool ended. Each `ToolStarted` has exactly one.
    ToolEnded {
        /// The framework id of the call.
        id: String,
        /// How it ended.
        status: ToolStatus,
        /// The time of the call.
        duration: Duration,
    },
    /// The run took late messages from its source.
    MessagesTaken {
        /// Their ids.
        ids: Vec<String>,
    },
    /// Compaction made a request smaller.
    ContextReduced {
        /// The tokens before.
        before: u64,
        /// The tokens after.
        after: u64,
    },
    /// The state of the session changed. A program that saves during a run does it now.
    SessionChanged,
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

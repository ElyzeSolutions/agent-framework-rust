//! Something that can run.

mod input;
mod note;
mod run;

use std::sync::Arc;

use agent_framework_transcript::Tokenizer;
use agent_framework_types::{AgentResponse, AgentResponseUpdate, Message, Result};

pub use input::IntoMessages;
pub use note::HostNote;
pub use run::{AgentExt, Run};

use crate::{
    ChatOptions, CompactionStrategy, Delivery, MessageSource, MiddlewareSet, ResponseStream,
    RunLimits, RunObserver, Session, StopToken, Tool, Values,
};

/// The answer of an agent: updates, and one final answer.
pub type AgentStream = ResponseStream<AgentResponseUpdate, AgentResponse>;

/// Who runs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AgentInfo {
    /// The id. It is unique.
    pub id: Arc<str>,
    /// The name. It goes on each message that the agent writes.
    pub name: Option<Arc<str>>,
    /// What the agent is for. Another agent reads it when this one is its tool.
    pub description: Option<Arc<str>>,
}

/// Something that takes messages and gives an answer: a model with tools, a workflow, or an agent on another machine.
///
/// Call it with [`AgentExt::run`].
pub trait Agent: Send + Sync {
    /// Who it is.
    fn info(&self) -> &AgentInfo;

    /// The tools that it has in each run, with the ones of its open connections. An agent that does not know them, for example one on
    /// another machine, gives none. An evaluation reads them for an answer that does not say which tools the model saw.
    fn tools(&self) -> Vec<Tool> {
        Vec::new()
    }

    /// Runs one time. Nothing starts before the first read of the stream, and a dropped stream stops the run.
    fn respond(&self, request: RunRequest) -> AgentStream;

    /// The keys of a session that belong to this agent alone: handles of its service. When the agent is a tool and shares the session
    /// of its caller, these values stay apart.
    fn session_keys(&self) -> Vec<String> {
        Vec::new()
    }

    /// The keys of a session in which this agent keeps its approvals. Two agents that share a session need different ones.
    fn approval_keys(&self) -> Vec<String> {
        Vec::new()
    }

    /// The keys of a session in which the context providers of this agent keep their state. A host that takes state from a screen
    /// must not let it write them.
    fn provider_keys(&self) -> Vec<String> {
        Vec::new()
    }

    /// True when the agent itself remembers something between two runs, outside of the session. A workflow does. One such agent is for
    /// one conversation, so a server must not use it for all people. An agent that wraps another one passes this on.
    fn keeps_state(&self) -> bool {
        false
    }

    /// The keys of a session in which this agent keeps the messages. A host that saves the messages itself leaves them out.
    fn history_keys(&self) -> Vec<String> {
        Vec::new()
    }

    /// Hears what a host did with a conversation outside of a run. An agent with labels for its messages needs it, others do nothing.
    /// An agent that wraps another one passes it on.
    ///
    /// # Errors
    ///
    /// The state in the session does not allow it. The host must not store the conversation then.
    fn note(&self, session: &Session, note: HostNote<'_>) -> Result<()> {
        let _ = (session, note);
        Ok(())
    }
}

/// What one run gets.
#[derive(Clone, Default)]
pub struct RunRequest {
    /// The new messages.
    pub input: Vec<Message>,
    /// The conversation. Without one, the run knows only its input and keeps nothing.
    pub session: Option<Session>,
    /// Options of this run. They go over the ones of the agent.
    pub options: ChatOptions,
    /// Values of the program for tools, middleware and the transport.
    pub values: Values,
    /// Middleware of this run. It is inside of the middleware of the agent.
    pub middleware: MiddlewareSet,
    /// How the model service sends its answers. The caller can read a stream or the whole answer in both cases.
    pub delivery: Delivery,
    /// Limits of this run. They take the place of the ones of the agent.
    pub limits: Option<RunLimits>,
    /// Makes the messages smaller. It takes the place of the one of the agent.
    pub compaction: Compaction,
    /// Stops the run in order.
    pub stop: StopToken,
    /// Sees the events of the run.
    pub observer: Option<Arc<dyn RunObserver>>,
    /// Gives messages that arrive while the run works.
    pub late_messages: Option<Arc<dyn MessageSource>>,
}

impl RunRequest {
    /// A run with these messages.
    pub fn new(input: impl IntoMessages) -> Self {
        Self {
            input: input.into_messages(),
            ..Self::default()
        }
    }
}

/// How messages get smaller, and how their tokens are counted.
#[derive(Clone, Default)]
pub struct Compaction {
    /// The strategy. Without one, all messages stay.
    pub strategy: Option<Arc<dyn CompactionStrategy>>,
    /// The counter. Without one, the counter of the strategy counts. Without both, nobody counts tokens.
    pub tokenizer: Option<Arc<dyn Tokenizer>>,
}

impl Compaction {
    /// A strategy with its own counter.
    pub fn new(strategy: impl CompactionStrategy + 'static) -> Self {
        Self {
            strategy: Some(Arc::new(strategy)),
            tokenizer: None,
        }
    }

    /// Fills what is missing here with the other one.
    #[must_use]
    pub fn or(self, other: &Self) -> Self {
        Self {
            strategy: self.strategy.or_else(|| other.strategy.clone()),
            tokenizer: self.tokenizer.or_else(|| other.tokenizer.clone()),
        }
    }
}

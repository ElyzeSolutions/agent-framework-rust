//! Something that can run.

mod input;
mod note;
mod own_state;
mod run;
mod setup;
mod state;
#[cfg(feature = "schema")]
mod typed;

use std::sync::Arc;

use agent_framework_transcript::Tokenizer;
use agent_framework_types::{AgentResponse, AgentResponseUpdate, Message, Result};

pub use input::IntoMessages;
pub use note::HostNote;
pub use own_state::{OwnState, OwnerMark};
pub use run::{AgentExt, Run};
pub use setup::{AgentSetup, HistorySetup};
pub use state::StateId;
#[cfg(feature = "schema")]
pub use typed::{TypedAnswer, TypedRun};

use crate::{
    ChatOptions, CompactionStrategy, Delivery, InnerLease, MessageSource, MiddlewareSet,
    ResponseStream, RunLease, RunLimits, RunObserver, Session, StopToken, Tool, Values,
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

    /// The memories that this agent uses outside of the session: its own, and the ones of all agents that it holds, also behind a tool.
    /// A workflow has one. Two agents with the same name in this list share what a person wrote. An agent that wraps another one passes
    /// this on.
    ///
    /// A host that takes a new agent for each request reads it. [`own_state`](Self::own_state) is for a host that lets one person use
    /// the same agent again: it says to whom the conversations inside belong.
    fn state_ids(&self) -> Vec<StateId> {
        self.tools().iter().flat_map(Tool::state_ids).collect()
    }

    /// True when the agent, or one that it holds, remembers something between two runs outside of the session. A workflow does. One such
    /// agent is for one conversation, so a server must not use it for all people.
    ///
    /// The usual answer is whether there is an [`own_state`](Self::own_state) or one of the [`state_ids`](Self::state_ids). An agent that
    /// cannot name what it keeps answers `true`. An agent that wraps another one passes this on.
    fn keeps_state(&self) -> bool {
        self.own_state().is_some() || !self.state_ids().is_empty()
    }

    /// True when the chat and tool middleware and the gates of a request work in this agent. An agent whose model and tools run in another
    /// place cannot do it: it leaves them out and writes a warning, or refuses the run. Middleware can protect something, so a part that
    /// brings some of its own must ask first. An agent that wraps another one passes this on.
    fn runs_middleware(&self) -> bool {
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

    /// What this agent keeps itself, and not in the session of its caller. An agent without such a thing gives nothing, and an agent
    /// around another one gives the state of the one inside.
    ///
    /// Such an agent also has no place for the middleware of a run.
    fn own_state(&self) -> Option<&dyn OwnState> {
        None
    }

    /// Who keeps the messages of this agent. Nothing means that nobody can say it, for example for an agent on another machine. A
    /// host that must keep the messages itself then refuses the agent.
    fn setup(&self) -> Option<AgentSetup> {
        None
    }

    /// Whether the model service keeps the conversation of a run with these options. `None`: the agent does not know. A host that has
    /// the conversation itself reads it, so that a run does not go on with an old conversation of the service.
    fn service_keeps(&self, options: &ChatOptions) -> Option<bool> {
        self.setup().map(|setup| setup.service_keeps(options))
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

    /// Takes the session for this run, when it has one. The session is free again when the lease is dropped.
    ///
    /// When an agent around this one holds the session and passed its right on with [`RunLease::for_inner`], both work under it.
    ///
    /// # Errors
    ///
    /// Another run uses the session.
    pub fn take_session(&mut self) -> Result<Option<RunLease>> {
        // It is for this run only. A tool of the run can start other agents.
        let outer = self.values.typed_mut().remove::<InnerLease>();
        let Some(session) = &self.session else {
            return Ok(None);
        };
        let shared = outer.and_then(|outer| outer.of(session));
        shared.map_or_else(|| session.begin_run(), Ok).map(Some)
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
            strategy: Some(crate::share(strategy, |it| it)),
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

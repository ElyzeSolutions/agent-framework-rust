//! The agent.

use std::fmt;
use std::sync::Arc;

use agent_framework_agent::with_middleware;
use agent_framework_core::telemetry::{features, mark_feature_used};
use agent_framework_core::{
    Agent, AgentInfo, AgentStream, ChatOptions, RunRequest, Session, StateId, Tool,
};
use agent_framework_telemetry::{RunFacts, RunSpan};

use crate::client::Setup;
use crate::run::run;
use crate::{ClaudeAgentBuilder, ClaudeClient, ClaudeOptions, SystemPrompt};

/// The name of the provider in the telemetry.
const PROVIDER: &str = "anthropic.claude";

/// An agent whose work happens in a Claude Code program.
///
/// Each run starts a program and ends it, also when the run stops or the stream is dropped. The session keeps the id of the
/// conversation as its [`service_id`](agent_framework_core::Session::service_id). Without a session, each run is a new conversation.
///
/// Of the options of a run, `model`, `tools` and `extra["permission_mode"]` count. Claude Code has its own loop, so the limits, the
/// compaction and the middleware for model and tool calls of a run do not count. The middleware for the whole run does.
#[derive(Clone)]
pub struct ClaudeAgent(pub(crate) Arc<Parts>);

pub(crate) struct Parts {
    pub(crate) info: AgentInfo,
    pub(crate) setup: Setup,
    /// The program of the caller. Then `setup` does not count.
    pub(crate) client: Option<ClaudeClient>,
}

impl ClaudeAgent {
    /// Starts the settings of an agent.
    pub fn builder() -> ClaudeAgentBuilder {
        ClaudeAgentBuilder::default()
    }

    /// The settings of the programs that this agent starts.
    #[must_use]
    pub fn options(&self) -> &ClaudeOptions {
        &self.0.setup.options
    }

    /// The program of the caller, when there is one.
    #[must_use]
    pub fn client(&self) -> Option<&ClaudeClient> {
        self.0.client.as_ref()
    }
}

/// Opens the span of a run.
fn span(agent: &Parts, request: &mut RunRequest) -> RunSpan {
    RunSpan::open(&mut request.values, || {
        let mut facts = RunFacts::new(&agent.info, &request.input);
        facts.provider = PROVIDER;
        let options = match &agent.client {
            Some(client) => client.options(),
            None => &agent.setup.options,
        };
        let mut own = ChatOptions {
            model: options.model.clone(),
            tools: agent.setup.tools.clone(),
            ..ChatOptions::default()
        };
        if let Some(SystemPrompt::Text(text)) = &options.system_prompt {
            own.instructions = Some(text.as_str().into());
        }
        facts.options = own.merge(&request.options);
        let id = request.session.as_ref().and_then(Session::service_id);
        facts.conversation = id.and_then(|id| id.as_str().map(str::to_owned));
        facts.stop = request.stop.clone();
        facts
    })
}

impl Agent for ClaudeAgent {
    fn info(&self) -> &AgentInfo {
        &self.0.info
    }

    fn tools(&self) -> Vec<Tool> {
        let client = self.0.client.as_ref();
        let setup = client.map_or(&self.0.setup, |client| &client.0.setup);
        setup.tools.clone()
    }

    /// A client of the program has one conversation.
    fn state_ids(&self) -> Vec<StateId> {
        let client = self.0.client.iter();
        let client = client.map(|client| client.0.conversation.clone());
        let tools = self.tools();
        client
            .chain(tools.iter().flat_map(Tool::state_ids))
            .collect()
    }

    fn respond(&self, request: RunRequest) -> AgentStream {
        let agent = self.clone();
        with_middleware(self, request, move |mut request| {
            let parts = Arc::clone(&agent.0);
            AgentStream::from_future(async move {
                mark_feature_used(features::CLAUDE);
                let span = span(&parts, &mut request);
                let work = |out| async move { run(&parts, request, out).await };
                Ok(span.around(|| AgentStream::generate(work)))
            })
        })
    }
}

impl fmt::Debug for ClaudeAgent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ClaudeAgent")
            .field("info", &self.0.info)
            .field("options", &self.0.setup.options)
            .field("tools", &self.0.setup.tools)
            .field("client", &self.0.client)
            .finish()
    }
}

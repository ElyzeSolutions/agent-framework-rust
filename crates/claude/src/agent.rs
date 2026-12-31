//! The agent.

use std::fmt;
use std::sync::Arc;

use agent_framework_agent::with_middleware;
use agent_framework_core::{Agent, AgentInfo, AgentStream, RunRequest, Tool, keys};

use crate::client::Setup;
use crate::run::run;
use crate::{ClaudeAgentBuilder, ClaudeClient, ClaudeOptions};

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

impl Agent for ClaudeAgent {
    fn info(&self) -> &AgentInfo {
        &self.0.info
    }

    fn tools(&self) -> Vec<Tool> {
        let client = self.0.client.as_ref();
        let setup = client.map_or(&self.0.setup, |client| &client.0.setup);
        setup.tools.clone()
    }

    fn respond(&self, request: RunRequest) -> AgentStream {
        let agent = self.clone();
        with_middleware(&self.0.info, request, move |request| {
            let parts = Arc::clone(&agent.0);
            AgentStream::generate(|out| async move { run(&parts, request, out).await })
        })
    }

    fn approval_keys(&self) -> Vec<String> {
        vec![keys::APPROVALS.to_owned()]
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

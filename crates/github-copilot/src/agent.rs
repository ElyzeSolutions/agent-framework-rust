//! The agent.

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use agent_framework_agent::{Providers, with_middleware};
use agent_framework_core::telemetry::{features, mark_feature_used};
use agent_framework_core::types::Result;
use agent_framework_core::{
    Agent, AgentContext, AgentInfo, AgentStream, ChatOptions, Middleware, RunRequest, Session,
    StateId, Tool,
};
use agent_framework_telemetry::{RunFacts, RunSpan};
use copilot_sdk::Client;

use crate::callbacks::ApprovalCallback;
use crate::client::Clients;
use crate::run::run;
use crate::{CopilotOptions, GitHubCopilotAgentBuilder, ProgramOptions};

/// The name of the provider in the telemetry.
const PROVIDER: &str = "github.copilot";

/// An agent whose work happens in a GitHub Copilot program.
///
/// All runs share one program. It starts with the first run, and it ends with the last copy of the agent, or with
/// [`stop`](Self::stop). The session keeps the id of the conversation as its
/// [`service_id`](agent_framework_core::Session::service_id). Runs of one conversation go one after the other.
///
/// Of the options of a run, `model`, `tools` and `response_format` count, and a value of the type [`CopilotOptions`]. GitHub Copilot
/// has its own loop, so the limits, the compaction and the middleware for model and tool calls of a run do not count. The middleware
/// for the whole run does.
#[derive(Clone)]
pub struct GitHubCopilotAgent(pub(crate) Arc<Parts>);

pub(crate) struct Parts {
    pub(crate) info: AgentInfo,
    pub(crate) clients: Clients,
    pub(crate) tools: Vec<Tool>,
    pub(crate) options: CopilotOptions,
    pub(crate) approve: Option<ApprovalCallback>,
    pub(crate) providers: Providers,
    pub(crate) middleware: Vec<Arc<dyn Middleware<AgentContext>>>,
    pub(crate) session_keys: Vec<String>,
    pub(crate) warned_about_hooks: AtomicBool,
}

impl GitHubCopilotAgent {
    /// Starts the settings of an agent.
    pub fn builder() -> GitHubCopilotAgentBuilder {
        GitHubCopilotAgentBuilder::default()
    }

    /// The settings of the conversations, with the instructions and with the values from the environment.
    #[must_use]
    pub fn options(&self) -> &CopilotOptions {
        &self.0.options
    }

    /// The settings of the program. There are none for a client of the caller.
    #[must_use]
    pub fn program(&self) -> Option<&ProgramOptions> {
        self.0.clients.options()
    }

    /// The client of the caller, when there is one.
    #[must_use]
    pub fn client(&self) -> Option<&Client> {
        self.0.clients.client()
    }

    /// Starts the program now, not with the first run.
    ///
    /// # Errors
    ///
    /// The program does not start, or it is too old.
    pub async fn start(&self) -> Result<()> {
        self.0.clients.start().await.map(drop)
    }

    /// Whether the agent has a program, or has looked at the one of the caller.
    pub async fn is_started(&self) -> bool {
        self.0.clients.is_started().await
    }

    /// Ends the program, also for the runs that still use it. A later run starts a new one. A client of the caller goes on.
    pub async fn stop(&self) {
        self.0.clients.stop().await;
    }
}

/// Opens the span of a run.
fn span(agent: &Parts, request: &mut RunRequest) -> RunSpan {
    let changes = request.values.get::<CopilotOptions>();
    let model = changes.and_then(|options| options.model.clone());
    RunSpan::open(&mut request.values, || {
        let mut facts = RunFacts::new(&agent.info, &request.input);
        facts.provider = PROVIDER;
        let mut own = ChatOptions {
            model: model.or_else(|| agent.options.model.clone()),
            tools: agent.tools.clone(),
            ..ChatOptions::default()
        };
        let message = agent.options.system_message.as_ref();
        if let Some(text) = message.and_then(|message| message.content.as_deref()) {
            own.instructions = Some(text.into());
        }
        facts.options = own.merge(&request.options);
        let id = request.session.as_ref().and_then(Session::service_id);
        facts.conversation = id.and_then(|id| id.as_str().map(str::to_owned));
        facts.stop = request.stop.clone();
        facts
    })
}

impl Agent for GitHubCopilotAgent {
    fn info(&self) -> &AgentInfo {
        &self.0.info
    }

    fn tools(&self) -> Vec<Tool> {
        self.0.tools.clone()
    }

    fn respond(&self, mut request: RunRequest) -> AgentStream {
        let own = self.0.middleware.iter().cloned();
        request.middleware.agent.splice(0..0, own);
        let agent = self.clone();
        with_middleware(self, request, move |mut request| {
            let parts = Arc::clone(&agent.0);
            AgentStream::from_future(async move {
                mark_feature_used(features::GITHUB_COPILOT);
                let span = span(&parts, &mut request);
                let work = |out| async move { run(&parts, request, out).await };
                Ok(span.around(|| AgentStream::generate(work)))
            })
        })
    }

    fn provider_keys(&self) -> Vec<String> {
        let providers = self.0.providers.iter();
        providers.map(|provider| provider.id().to_owned()).collect()
    }

    fn state_ids(&self) -> Vec<StateId> {
        let mut all: Vec<_> = self.0.tools.iter().flat_map(Tool::state_ids).collect();
        all.extend(self.0.providers.state_ids());
        all
    }

    fn history_keys(&self) -> Vec<String> {
        let histories = self.0.providers.histories();
        histories
            .map(|history| history.store.id().to_owned())
            .collect()
    }

    fn session_keys(&self) -> Vec<String> {
        self.0.session_keys.clone()
    }

    fn approval_keys(&self) -> Vec<String> {
        let middleware = self.0.middleware.iter();
        middleware.flat_map(|one| one.session_keys()).collect()
    }
}

impl fmt::Debug for GitHubCopilotAgent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GitHubCopilotAgent")
            .field("info", &self.0.info)
            .field("options", &self.0.options)
            .field("program", &self.program())
            .field("tools", &self.0.tools)
            .finish_non_exhaustive()
    }
}

//! The agent of the framework: a model with instructions, tools, providers and middleware.

mod builder;
mod conversation;
mod each_call;
mod finish;
mod for_run;
mod input;
mod record;
mod run;
mod setup;
mod source;
mod stopped;

use std::collections::BTreeSet;
use std::fmt;
use std::sync::Arc;

use agent_framework_core::telemetry::log_text;
use agent_framework_core::types::{JsonMap, Result};
use agent_framework_core::{
    Agent, AgentInfo, AgentSetup, AgentStream, ChatClient, ChatOptions, HistorySetup, HostNote,
    RunRequest, SaveContext, Session, StateId, Tool, ToolSource, share,
};
use agent_framework_engine::ToolLoop;
use tokio::sync::Mutex;

pub use builder::ChatAgentBuilder;
pub use finish::run_end;
pub use for_run::{RunClient, RunHistory};
pub use setup::OwnKeys;
pub use source::RunToolSources;
pub use stopped::{KeptQuestion, SaveStoppedRuns};

use crate::{AgentClient, AgentTool, Providers};
use builder::Settings;

/// A model with instructions, tools, context providers and middleware.
///
/// One object serves many conversations at the same time: the state of a conversation is in its
/// [`Session`](agent_framework_core::Session). A copy is the same agent. Nothing changes an agent; [`ChatAgent::to_builder`] makes a
/// changed one.
///
/// ```
/// use agent_framework_agent::ChatAgent;
/// use agent_framework_core::{AgentExt, ChatClient, Session, types::Result};
///
/// # async fn example(client: impl ChatClient + 'static) -> Result<()> {
/// let agent = ChatAgent::builder(client)
///     .name("guide")
///     .instructions("Answer in one sentence.")
///     .build()?;
/// let session = Session::new();
/// let answer = agent.run("What is the capital of France?").session(&session).await?;
/// println!("{}", answer.text());
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct ChatAgent(Arc<Parts>);

struct Parts {
    settings: Settings,
    info: AgentInfo,
    providers: Providers,
    tool_loop: ToolLoop,
    /// The client is open. The lock is held while it closes.
    is_open: Mutex<bool>,
}

impl ChatAgent {
    /// Starts an agent with this model. It can be an `Arc` that other parts use too.
    pub fn builder(client: impl ChatClient + 'static) -> ChatAgentBuilder {
        ChatAgentBuilder::new(share(client, |it| it))
    }

    /// Starts another agent with the settings of this one, and with the same id.
    pub fn to_builder(&self) -> ChatAgentBuilder {
        ChatAgentBuilder::from_agent(self)
    }

    /// Starts a tool that gives its work to this agent.
    pub fn to_tool(&self) -> AgentTool {
        AgentTool::new(self.clone())
    }

    /// This agent as a model client, for a program that knows only models.
    #[must_use]
    pub fn to_client(&self) -> AgentClient {
        AgentClient::of_chat_agent(self, self.0.settings.telemetry_provider.as_deref())
    }

    /// The model.
    #[must_use]
    pub fn client(&self) -> &Arc<dyn ChatClient> {
        self.0.tool_loop.client()
    }

    /// The options of each run.
    #[must_use]
    pub fn options(&self) -> &ChatOptions {
        &self.0.settings.options
    }

    /// True when it saves its history after each model call, see [`ChatAgentBuilder::save_each_call`].
    #[must_use]
    pub fn saves_each_call(&self) -> bool {
        self.0.settings.saves_each_call
    }

    /// JSON of the program that nobody else reads.
    #[must_use]
    pub fn additional_properties(&self) -> &JsonMap {
        &self.0.settings.additional_properties
    }

    /// The context providers. An outer loop runs the ones that work once for each turn.
    #[must_use]
    pub fn providers(&self) -> &Providers {
        &self.0.providers
    }

    /// The tool sources, for example servers with tools.
    #[must_use]
    pub fn tool_sources(&self) -> &[Arc<dyn ToolSource>] {
        &self.0.settings.sources
    }

    /// Opens all tool sources in their order, so that a program sees a failure at its start. Without it each source opens itself in
    /// the first run.
    ///
    /// After it the agent also owns the client, and [`close`](Self::close) closes it. Do not call it when other agents still need the
    /// same client after this one.
    ///
    /// # Errors
    ///
    /// A source failed. The client and the sources that were open are closed again.
    pub async fn open(&self) -> Result<()> {
        *self.0.is_open.lock().await = true;
        let opened = source::open_all(&self.0.settings.sources).await;
        if opened.is_err()
            && let Err(second) = self.close_client().await
        {
            tracing::warn!(error = %log_text(&second), "the client did not close after a tool source failed");
        }
        opened
    }

    /// Closes all tool sources in the reverse order, and after [`open`](Self::open) also the client. A second call does nothing.
    ///
    /// # Errors
    ///
    /// The first error. The other parts are closed too.
    pub async fn close(&self) -> Result<()> {
        let closed = source::close_all(&self.0.settings.sources).await;
        closed.and(self.close_client().await)
    }

    async fn close_client(&self) -> Result<()> {
        let mut is_open = self.0.is_open.lock().await;
        if !*is_open {
            return Ok(());
        }
        let closed = self.client().close().await;
        // A caller that stopped to wait leaves it open, so the next call closes it.
        *is_open = false;
        closed
    }
}

impl Agent for ChatAgent {
    fn runs_middleware(&self) -> bool {
        true
    }

    fn info(&self) -> &AgentInfo {
        &self.0.info
    }

    fn tools(&self) -> Vec<Tool> {
        let settings = &self.0.settings;
        let mut tools = settings.options.tools.clone();
        for source in &settings.sources {
            tools.extend(source.known_tools());
        }
        tools
    }

    fn respond(&self, request: RunRequest) -> AgentStream {
        run::start(self.clone(), request)
    }

    fn state_ids(&self) -> Vec<StateId> {
        let tools = self.tools();
        let mut all: Vec<_> = tools.iter().flat_map(Tool::state_ids).collect();
        all.extend(self.0.providers.state_ids());
        all.extend_from_slice(&self.client().info().state_ids);
        all
    }

    fn session_keys(&self) -> Vec<String> {
        let own = self.0.settings.session_keys.iter().cloned();
        let client = self.client().info().session_keys.iter();
        let keys: BTreeSet<String> = own.chain(client.map(|&key| key.to_owned())).collect();
        keys.into_iter().collect()
    }

    fn approval_keys(&self) -> Vec<String> {
        setup::approval_keys(&self.0.settings.middleware)
    }

    fn provider_keys(&self) -> Vec<String> {
        self.0.providers.keys()
    }

    fn history_keys(&self) -> Vec<String> {
        self.0.providers.history_keys()
    }

    fn note(&self, session: &Session, note: HostNote<'_>) -> Result<()> {
        if let HostNote::Closed(ids) = note {
            for one in &self.0.settings.middleware.tool {
                one.on_rejected(session, ids);
            }
        }
        self.0.providers.note(session, note)
    }

    fn setup(&self) -> Option<AgentSetup> {
        let histories = self.0.providers.histories().map(|history| HistorySetup {
            id: history.store.id().to_owned(),
            loads: history.load,
            saves: history.save_input
                || history.save_answers
                || history.save_context != SaveContext::No,
            in_session: history.store.is_in_session(),
        });
        Some(AgentSetup {
            service_stores: self.client().info().stores_by_default,
            options: self.0.settings.options.clone(),
            histories: histories.collect(),
        })
    }

    fn service_keeps(&self, options: &ChatOptions) -> Option<bool> {
        let store = options.store.or(self.0.settings.options.store);
        Some(store.unwrap_or(self.client().info().stores_by_default))
    }
}

impl fmt::Debug for ChatAgent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ChatAgent")
            .field("info", &self.0.info)
            .finish_non_exhaustive()
    }
}

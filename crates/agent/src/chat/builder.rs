//! Makes an agent.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use agent_framework_core::types::{JsonMap, Result};
use agent_framework_core::{
    AgentInfo, ChatClient, ChatOptions, Compaction, ContextProvider, Instructions, IntoTools,
    MiddlewareSet, ToolChoice, ToolSource, join_tools,
};
use agent_framework_engine::{LoopConfig, ToolLoop};

use super::source::Sources;
use super::{ChatAgent, Parts};
use crate::Providers;

/// An option with JSON for the tools. It is for the framework, so the service never gets it.
const TOOL_VALUES: &str = "additional_function_arguments";

/// Takes the JSON for the tools out of the options.
pub(super) fn take_tool_values(options: &mut ChatOptions) -> JsonMap {
    match options.extra.remove(TOOL_VALUES) {
        Some(serde_json::Value::Object(values)) => values,
        _ => JsonMap::new(),
    }
}

/// What a program says about an agent.
#[derive(Clone, Default)]
pub(super) struct Settings {
    pub(super) options: ChatOptions,
    /// JSON for the tools of each run.
    pub(super) tool_values: JsonMap,
    pub(super) context_providers: Vec<Arc<dyn ContextProvider>>,
    pub(super) sources: Sources,
    pub(super) middleware: MiddlewareSet,
    pub(super) compaction: Compaction,
    pub(super) saves_each_call: bool,
    pub(super) saves_stopped_runs: bool,
    pub(super) records_tools: bool,
    pub(super) telemetry_provider: Option<Arc<str>>,
    pub(super) session_keys: Vec<String>,
    pub(super) additional_properties: JsonMap,
}

/// Collects the settings of a [`ChatAgent`].
#[derive(Clone)]
#[must_use = "`build` makes the agent"]
pub struct ChatAgentBuilder {
    client: Arc<dyn ChatClient>,
    info: AgentInfo,
    config: LoopConfig,
    settings: Settings,
}

impl ChatAgentBuilder {
    pub(super) fn new(client: Arc<dyn ChatClient>) -> Self {
        let options = ChatOptions {
            tool_choice: Some(ToolChoice::AUTO),
            ..ChatOptions::default()
        };
        Self {
            client,
            info: AgentInfo::default(),
            config: LoopConfig::default(),
            settings: Settings {
                options,
                ..Settings::default()
            },
        }
    }

    pub(super) fn from_agent(agent: &ChatAgent) -> Self {
        let Parts {
            settings,
            info,
            tool_loop,
            ..
        } = &*agent.0;
        Self {
            client: Arc::clone(tool_loop.client()),
            info: info.clone(),
            config: tool_loop.config().clone(),
            settings: settings.clone(),
        }
    }

    /// Sets the id. Without one, the agent gets a new one.
    pub fn id(mut self, id: impl Into<Arc<str>>) -> Self {
        self.info.id = id.into();
        self
    }

    /// Sets the name. It goes on each message of the agent.
    pub fn name(mut self, name: impl Into<Arc<str>>) -> Self {
        self.info.name = Some(name.into());
        self
    }

    /// Says what the agent is for. Another agent reads it when this one is its tool.
    pub fn description(mut self, description: impl Into<Arc<str>>) -> Self {
        self.info.description = Some(description.into());
        self
    }

    /// Adds instructions after the ones that are there.
    pub fn instructions(mut self, instructions: impl Into<Instructions>) -> Self {
        let more = instructions.into();
        let known = self.settings.options.instructions.take();
        self.settings.options.instructions = Some(match known {
            Some(known) => known.join(more),
            None => more,
        });
        self
    }

    /// Puts a text before the instructions that are there, with an empty line between them. It is for rules that hold for each agent
    /// of a program.
    pub fn instructions_first(mut self, text: &str) -> Self {
        let known = self.settings.options.instructions.take();
        self.settings.options.instructions = match known.filter(|known| !known.is_empty()) {
            Some(known) => Some(Instructions::from(format!("{text}\n")).join(known)),
            None => Some(text.trim().into()),
        };
        self
    }

    /// Adds a tool, or several.
    pub fn tools(mut self, tools: impl IntoTools) -> Self {
        self.settings.options.tools.extend(tools.into_tools());
        self
    }

    /// Adds tools that the agent learns only in a run.
    pub fn tool_source(self, source: impl ToolSource + 'static) -> Self {
        self.shared_tool_source(Arc::new(source))
    }

    /// Adds a source of tools that other parts use too.
    pub fn shared_tool_source(mut self, source: Arc<dyn ToolSource>) -> Self {
        self.settings.sources.push(source);
        self
    }

    /// Puts these options over the ones that are there, in the way of [`ChatOptions::merge`]. So instructions and tools are added.
    pub fn options(mut self, options: &ChatOptions) -> Self {
        self.settings.options = self.settings.options.merge(options);
        self
    }

    /// Adds a context provider or a [`History`](agent_framework_core::History) behind the ones that are there.
    pub fn provider(self, provider: impl ContextProvider + 'static) -> Self {
        self.shared_provider(Arc::new(provider))
    }

    /// Adds a context provider that other agents use too.
    pub fn shared_provider(mut self, provider: Arc<dyn ContextProvider>) -> Self {
        self.settings.context_providers.push(provider);
        self
    }

    /// Adds middleware inside of the one that is there.
    pub fn middleware(mut self, middleware: MiddlewareSet) -> Self {
        self.settings.middleware.extend(middleware);
        self
    }

    /// Takes this middleware in the place of the one that is there.
    pub fn replace_middleware(mut self, middleware: MiddlewareSet) -> Self {
        self.settings.middleware = middleware;
        self
    }

    /// Says how a request to the model becomes smaller. A run can have its own way, and what is missing here comes from the settings
    /// of the loop.
    pub fn compaction(mut self, compaction: Compaction) -> Self {
        self.settings.compaction = compaction;
        self
    }

    /// Changes the settings of the tool loop: its limits, and what happens when a tool fails.
    pub fn tool_loop(mut self, change: impl FnOnce(&mut LoopConfig)) -> Self {
        change(&mut self.config);
        self
    }

    /// Saves the history after each model call, before the tools of its answer start. Without it, the history is saved one time after
    /// a good run.
    ///
    /// So a run that breaks has its finished calls in the history. A run cannot use it together with a conversation that the model
    /// service has, except when the service keeps this run too.
    pub fn save_each_call(mut self, is_on: bool) -> Self {
        self.settings.saves_each_call = is_on;
        self
    }

    /// Keeps the question and the half answer when a person stops a run, or when the reader drops its stream. Without it, only the
    /// results of tools stay, and a run that had none leaves nothing. One run can choose it with
    /// [`SaveStoppedRuns`](crate::SaveStoppedRuns).
    ///
    /// - After a stop, the history has them when the run ends with its error `Cancelled`. After a drop the session has them, and the
    ///   next run gives them to the model and to the history.
    /// - Each message of the half answer has the property [`STOPPED_ANSWER`](crate::STOPPED_ANSWER).
    /// - Each call gets a result, so the next request is valid. A call whose arguments are not complete goes away, and so does a
    ///   reasoning without its signature.
    /// - The same question again is a new question.
    /// - **A program that filters answers needs a gate.** The saved text comes from the model. It can have parts that a middleware
    ///   would remove, or that it had not looked at yet. When the middleware closes the
    ///   [`SaveGate`](agent_framework_engine::SaveGate) of the run, only the question stays, because nobody allowed the answer yet.
    ///
    /// It does nothing for a run without a session, for a conversation that the service keeps, and for an answer that the caller can
    /// continue with a token. A run that fails with an error also stays as it is: the caller can send the same input again.
    pub fn save_stopped_runs(mut self, is_on: bool) -> Self {
        self.settings.saves_stopped_runs = is_on;
        self
    }

    /// Writes the definitions of all tools that the model saw into each answer, for a later evaluation. An evaluation that runs the
    /// agent itself asks for them with [`RecordTools`](agent_framework_core::RecordTools).
    ///
    /// It is off without this call, because it copies the schema of each tool into each answer.
    pub fn record_tools(mut self, is_on: bool) -> Self {
        self.settings.records_tools = is_on;
        self
    }

    /// Names the provider of the agent in the telemetry. It is `microsoft.agent_framework` without this call.
    pub fn telemetry_provider(mut self, name: impl Into<Arc<str>>) -> Self {
        self.settings.telemetry_provider = Some(name.into());
        self
    }

    /// Names a key of the session that belongs to this agent alone, for example a handle of its service. An agent that shares the
    /// session never sees it.
    pub fn session_key(mut self, key: impl Into<String>) -> Self {
        self.settings.session_keys.push(key.into());
        self
    }

    /// Adds JSON of the program. Only the program reads it, see [`ChatAgent::additional_properties`].
    pub fn property(mut self, key: impl Into<String>, value: impl Into<serde_json::Value>) -> Self {
        let properties = &mut self.settings.additional_properties;
        properties.insert(key.into(), value.into());
        self
    }

    /// Makes the agent.
    ///
    /// # Errors
    ///
    /// The settings do not fit together: two different tools have one name, two providers have one id, a limit or an option has a
    /// value that makes no sense.
    pub fn build(mut self) -> Result<ChatAgent> {
        let more = take_tool_values(&mut self.settings.options);
        self.settings.tool_values.extend(more);
        let options = &mut self.settings.options;
        options.validate()?;
        if let Some(choice) = &options.tool_choice {
            choice.validate()?;
        }
        let mut tools = Vec::new();
        join_tools(&mut tools, &options.tools)?;
        options.tools = tools;
        if options.model.is_none() {
            options.model.clone_from(&self.client.info().model);
        }
        if self.info.id.is_empty() {
            self.info.id = uuid::Uuid::new_v4().to_string().into();
        }
        Ok(ChatAgent(Arc::new(Parts {
            providers: Providers::new(self.settings.context_providers.clone())?,
            tool_loop: ToolLoop::from_shared(self.client, self.config)?,
            info: self.info,
            settings: self.settings,
            is_open: AtomicBool::new(false),
        })))
    }
}

//! The settings of an agent.

use std::path::PathBuf;
use std::sync::Arc;

use agent_framework_core::types::Result;
use agent_framework_core::{
    AgentInfo, ApprovalQuestion, Environment, IntoTools, Settings, join_tools,
};
use uuid::Uuid;

use crate::agent::Parts;
use crate::client::Setup;
use crate::{
    ClaudeAgent, ClaudeClient, ClaudeOptions, ClaudeSettings, Hook, Launcher, PermissionAnswer,
    PermissionQuestion, SystemPrompt, tools,
};

/// Makes a [`ClaudeAgent`].
#[must_use = "a builder makes nothing before `build`"]
pub struct ClaudeAgentBuilder {
    id: Option<String>,
    name: Option<String>,
    description: Option<String>,
    instructions: Option<String>,
    built_in_tools: Vec<String>,
    setup: Setup,
    client: Option<ClaudeClient>,
    env_file: Option<PathBuf>,
    environment: Environment,
}

impl Default for ClaudeAgentBuilder {
    fn default() -> Self {
        Self {
            id: None,
            name: None,
            description: None,
            instructions: None,
            built_in_tools: Vec::new(),
            setup: Setup::new(ClaudeOptions::default()),
            client: None,
            env_file: None,
            environment: Environment::default(),
        }
    }
}

impl ClaudeAgentBuilder {
    /// The id of the agent. Without one it gets a new one.
    pub fn id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self
    }

    /// The name.
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// What the agent is for.
    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// Who Claude is. It takes the place of the system prompt of the options.
    pub fn instructions(mut self, instructions: impl Into<String>) -> Self {
        self.instructions = Some(instructions.into());
        self
    }

    /// Tools of the framework that Claude can call. They run in this process.
    pub fn tools(mut self, tools: impl IntoTools) -> Self {
        self.setup.tools.extend(tools.into_tools());
        self
    }

    /// Tools of Claude Code, for example `Read`. With it, Claude Code has only the ones that you name here.
    pub fn built_in_tools<S: Into<String>>(mut self, names: impl IntoIterator<Item = S>) -> Self {
        self.built_in_tools
            .extend(names.into_iter().map(Into::into));
        self
    }

    /// The settings of Claude Code. A value that is missing comes from the file of [`env_file`](Self::env_file), and then from the
    /// environment, see [`ClaudeSettings`].
    pub fn options(mut self, options: ClaudeOptions) -> Self {
        self.setup.options = options;
        self
    }

    /// Decides at once about calls of tools that need an approval. A person can also decide after the run, see the
    /// [crate](crate) about approvals.
    ///
    /// A run cannot change it. When the function fails, the call is refused.
    pub fn on_function_approval<F, B>(mut self, decide: F) -> Self
    where
        F: Fn(ApprovalQuestion) -> B + Send + Sync + 'static,
        B: Future<Output = Result<bool>> + Send + 'static,
    {
        self.setup.approve = Some(Arc::new(move |call| Box::pin(decide(call))));
        self
    }

    /// Answers the questions of Claude Code at once.
    pub fn can_use_tool<F, B>(mut self, decide: F) -> Self
    where
        F: Fn(PermissionQuestion) -> B + Send + Sync + 'static,
        B: Future<Output = Result<PermissionAnswer>> + Send + 'static,
    {
        self.setup.permissions = Some(Arc::new(move |question| Box::pin(decide(question))));
        self
    }

    /// Adds a function that Claude Code calls at an event.
    pub fn hook(mut self, hook: Hook) -> Self {
        self.setup.hooks.push(hook);
        self
    }

    /// Another way to start the program, for example a fake one in a test.
    pub fn launcher(mut self, launcher: impl Launcher + 'static) -> Self {
        self.setup.launcher = Arc::new(launcher);
        self
    }

    /// A program of the caller. Then all runs are one conversation, and the settings, tools and functions of the client count in place
    /// of the ones here. Such a run gives no approval request: without a function that decides, the call is refused.
    pub fn client(mut self, client: ClaudeClient) -> Self {
        self.client = Some(client);
        self
    }

    /// A file with lines like `CLAUDE_AGENT_MODEL=sonnet`. It wins over the environment.
    pub fn env_file(mut self, path: impl Into<PathBuf>) -> Self {
        self.env_file = Some(path.into());
        self
    }

    /// Other variables than the ones of the process, for the settings.
    pub fn environment(mut self, environment: Environment) -> Self {
        self.environment = environment;
        self
    }

    /// Makes the agent. No program starts yet.
    ///
    /// # Errors
    ///
    /// The file cannot be read, a setting is not a number, two tools have the same name, or Claude Code cannot call a tool.
    pub fn build(self) -> Result<ClaudeAgent> {
        let mut setup = self.setup;
        let mut all = Vec::new();
        join_tools(&mut all, &setup.tools)?;
        tools::check(&all)?;
        setup.tools = all;
        let options = &mut setup.options;
        if let Some(instructions) = self.instructions {
            options.system_prompt = Some(SystemPrompt::Text(instructions));
        }
        if !self.built_in_tools.is_empty() {
            options.built_in_tools = Some(self.built_in_tools);
        }
        if let Some(client) = &self.client {
            // The settings of the program are its own. A wrong variable of this process is no problem for it.
            client.options().warn_when_not_verbatim(
                "The injected ClaudeSDKClient does not set verbatim_prompts=True",
            );
        } else {
            let mut settings =
                Settings::new(ClaudeSettings::PREFIX).with_environment(self.environment);
            if let Some(path) = self.env_file {
                settings = settings.with_env_file(path)?;
            }
            ClaudeSettings::of(options)
                .load(&settings)?
                .put_into(options);
            options.warn_when_not_verbatim("verbatim_prompts is disabled");
        }
        let id = self.id.unwrap_or_else(|| Uuid::new_v4().to_string());
        Ok(ClaudeAgent(Arc::new(Parts {
            info: AgentInfo {
                id: id.into(),
                name: self.name.map(Into::into),
                description: self.description.map(Into::into),
            },
            setup,
            client: self.client,
        })))
    }
}

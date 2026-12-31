//! The settings of an agent.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use agent_framework_agent::Providers;
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{
    AgentContext, AgentInfo, ApprovalQuestion, ContextProvider, Environment, IntoTools, Middleware,
    Settings, Tool, join_tools, share,
};
use agent_framework_program::Launcher;
use copilot_sdk::{Client, SystemMessageConfig};
use uuid::Uuid;

use crate::agent::Parts;
use crate::callbacks::ApprovalCallback;
use crate::client::Clients;
use crate::telemetry;
use crate::{CopilotOptions, GitHubCopilotAgent, GitHubCopilotSettings, ProgramOptions};

/// Makes a [`GitHubCopilotAgent`].
#[derive(Default)]
#[must_use = "a builder makes nothing before `build`"]
pub struct GitHubCopilotAgentBuilder {
    id: Option<String>,
    name: Option<String>,
    description: Option<String>,
    instructions: Option<String>,
    tools: Vec<Tool>,
    providers: Vec<Arc<dyn ContextProvider>>,
    middleware: Vec<Arc<dyn Middleware<AgentContext>>>,
    session_keys: Vec<String>,
    options: CopilotOptions,
    program: ProgramOptions,
    approve: Option<ApprovalCallback>,
    client: Option<Client>,
    launcher: Option<Arc<dyn Launcher>>,
    env_file: Option<PathBuf>,
    environment: Environment,
}

impl GitHubCopilotAgentBuilder {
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

    /// What the agent must do. It goes behind the system message of GitHub Copilot, or in place of it when the system message in the
    /// options has the mode `replace`.
    pub fn instructions(mut self, instructions: impl Into<String>) -> Self {
        self.instructions = Some(instructions.into());
        self
    }

    /// Tools of the framework that Copilot can call. They run in this process.
    pub fn tools(mut self, tools: impl IntoTools) -> Self {
        self.tools.extend(tools.into_tools());
        self
    }

    /// Adds a context provider. Its messages and instructions go before the input.
    pub fn context_provider(mut self, provider: impl ContextProvider + 'static) -> Self {
        self.providers.push(share(provider, |it| it));
        self
    }

    /// Adds middleware around each run. The one of a run is inside of it.
    pub fn middleware(mut self, middleware: impl Middleware<AgentContext> + 'static) -> Self {
        self.middleware.push(Arc::new(middleware));
        self
    }

    /// Names a key of the session that belongs to this agent alone, for example a handle of its service. An agent that shares the
    /// session never sees it.
    pub fn session_key(mut self, key: impl Into<String>) -> Self {
        self.session_keys.push(key.into());
        self
    }

    /// The settings of the conversations. A missing model or time limit comes from the file of [`env_file`](Self::env_file), and then
    /// from the environment, see [`GitHubCopilotSettings`].
    pub fn options(mut self, options: CopilotOptions) -> Self {
        self.options = options;
        self
    }

    /// The settings of the program that the agent starts. A missing value comes from the file or the environment too.
    pub fn program(mut self, program: ProgramOptions) -> Self {
        self.program = program;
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
        self.approve = Some(Arc::new(move |call| Box::pin(decide(call))));
        self
    }

    /// A client of the caller. The agent does not end it, and the settings of the program do not count.
    pub fn client(mut self, client: Client) -> Self {
        self.client = Some(client);
        self
    }

    /// Another way to start the program, for example a fake one in a test.
    pub fn launcher(mut self, launcher: impl Launcher + 'static) -> Self {
        self.launcher = Some(Arc::new(launcher));
        self
    }

    /// A file with lines like `GITHUB_COPILOT_MODEL=gpt-5`. It wins over the environment.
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
    /// The file cannot be read, a setting is not a number, two tools or two providers have the same name, or two functions decide about
    /// the same calls.
    pub fn build(self) -> Result<GitHubCopilotAgent> {
        let (mut options, mut program) = (self.options, self.program);
        if self.approve.is_some() && options.on_pre_tool_use.is_some() {
            let text = "on_function_approval and on_pre_tool_use cannot both be set. on_function_approval is deprecated; use on_pre_tool_use together with on_permission_request instead.";
            return Err(Error::new(ErrorKind::InvalidValue, text));
        }
        let mut tools = Vec::new();
        join_tools(&mut tools, &self.tools)?;
        if let Some(instructions) = self.instructions {
            let known = options.system_message.take().and_then(|known| known.mode);
            let mode = known.unwrap_or_else(|| "append".to_owned());
            let message = SystemMessageConfig::new().with_mode(mode);
            options.system_message = Some(message.with_content(instructions));
        }
        let mut settings =
            Settings::new(GitHubCopilotSettings::PREFIX).with_environment(self.environment);
        if let Some(path) = self.env_file {
            settings = settings.with_env_file(path)?;
        }
        let known = GitHubCopilotSettings {
            cli_path: program.cli_path.take(),
            model: options.model.take(),
            timeout: options.timeout.map(|timeout| timeout.as_secs_f64()),
            log_level: program.log_level.take(),
            base_directory: program.base_directory.take(),
            telemetry: None,
        };
        let known = known.load(&settings)?;
        program.cli_path = known.cli_path;
        program.log_level = known.log_level;
        program.base_directory = known.base_directory;
        if program.telemetry.is_none() {
            program.telemetry = known.telemetry.as_deref().and_then(telemetry::parse);
        }
        options.model = known.model.filter(|model| !model.is_empty());
        options.timeout = known.timeout.map(seconds).transpose()?;
        let id = self.id.unwrap_or_else(|| Uuid::new_v4().to_string());
        let clients = match self.client {
            Some(client) => Clients::given(client),
            None => Clients::program(program, self.launcher),
        };
        Ok(GitHubCopilotAgent(Arc::new(Parts {
            info: AgentInfo {
                id: id.into(),
                name: self.name.map(Into::into),
                description: self.description.map(Into::into),
            },
            clients,
            tools,
            options,
            approve: self.approve,
            providers: Providers::new(self.providers)?,
            middleware: self.middleware,
            session_keys: self.session_keys,
            warned_about_hooks: AtomicBool::new(false),
        })))
    }
}

fn seconds(timeout: f64) -> Result<Duration> {
    let duration = Duration::try_from_secs_f64(timeout);
    let duration = duration.ok().filter(|timeout| !timeout.is_zero());
    duration.ok_or_else(|| {
        let text = "The timeout must be a number of seconds above zero.";
        Error::new(ErrorKind::InvalidValue, text)
    })
}

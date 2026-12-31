//! The settings of a conversation with GitHub Copilot.

use std::collections::BTreeMap;
use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::ResponseFormat;
use agent_framework_core::types::Result;
use copilot_sdk::hooks::{HookContext, PreToolUseInput, PreToolUseOutput};
use copilot_sdk::rpc::PermissionDecision;
use copilot_sdk::{
    CapiSessionOptions, CreateSessionOptions, McpServerConfig, NamedProviderConfig,
    SystemMessageConfig,
};

use crate::callbacks::{PermissionCallback, PermissionQuestion, PreToolUseCallback};

/// Changes any option that the SDK of GitHub Copilot knows.
pub type SessionSetup = Arc<dyn Fn(&mut CreateSessionOptions) + Send + Sync>;

/// The settings of a conversation.
///
/// The [builder](crate::GitHubCopilotAgentBuilder::options) takes the ones of the agent. One run can have its own: give them as a
/// value, `agent.run("Hi").value(CopilotOptions { .. })`. Each value that is set there wins over the one of the agent. The tools of
/// the run do not see this value.
#[derive(Clone, Default)]
pub struct CopilotOptions {
    /// The model, for example `gpt-5`. The model in the options of a run wins.
    pub model: Option<String>,
    /// How long a whole answer can take. The default is one minute. A stream has no limit.
    pub timeout: Option<Duration>,
    /// The form of the answer. The form in the options of a run wins.
    pub response_format: Option<ResponseFormat>,
    /// The system message. The mode `append` adds it to the one of GitHub Copilot, `replace` takes the place of it.
    pub system_message: Option<SystemMessageConfig>,
    /// The folder where Copilot works. Without it, it is the folder of the program.
    pub working_directory: Option<PathBuf>,
    /// The MCP servers. Copilot connects to them itself.
    pub mcp_servers: Option<BTreeMap<String, McpServerConfig>>,
    /// Your own model service. Then the models of GitHub are off.
    pub provider: Option<NamedProviderConfig>,
    /// More folders with files of instructions. An empty list removes the ones of the agent.
    pub instruction_directories: Option<Vec<PathBuf>>,
    /// Folders with skills. An empty list removes the ones of the agent.
    pub skill_directories: Option<Vec<PathBuf>>,
    /// The names of skills that are off.
    pub disabled_skills: Option<Vec<String>>,
    /// Copilot runs the hooks that stand in `.github/hooks` of the working folder. The default is no, so that a folder that somebody
    /// else wrote cannot start a program here.
    pub enable_file_hooks: Option<bool>,
    /// Answers the questions of Copilot at once. See [`with_permissions`](Self::with_permissions).
    pub on_permission_request: Option<PermissionCallback>,
    /// Runs before each tool. See [`with_pre_tool_use`](Self::with_pre_tool_use).
    pub on_pre_tool_use: Option<PreToolUseCallback>,
    /// Everything else that the SDK knows. See [`with_session`](Self::with_session).
    pub session: Option<SessionSetup>,
}

impl CopilotOptions {
    /// Answers the questions of Copilot at once: may this command run, may this file change. `None` leaves the question for a person,
    /// see the [crate](crate) about approvals. When the function fails, the answer is no.
    ///
    /// An answer "for the session" without a scope gets the scope of the question.
    #[must_use]
    pub fn with_permissions<F, B>(mut self, decide: F) -> Self
    where
        F: Fn(PermissionQuestion) -> B + Send + Sync + 'static,
        B: Future<Output = Result<Option<PermissionDecision>>> + Send + 'static,
    {
        self.on_permission_request = Some(Arc::new(move |question| Box::pin(decide(question))));
        self
    }

    /// Looks at each call before it runs, and can allow it, refuse it, or ask (`"ask"` leads to the permission question).
    ///
    /// Then this function decides about the tools that need an approval, also when it says nothing.
    #[must_use]
    pub fn with_pre_tool_use<F, B>(mut self, look: F) -> Self
    where
        F: Fn(PreToolUseInput, HookContext) -> B + Send + Sync + 'static,
        B: Future<Output = Option<PreToolUseOutput>> + Send + 'static,
    {
        self.on_pre_tool_use = Some(Arc::new(move |input, context| {
            Box::pin(look(input, context))
        }));
        self
    }

    /// Changes any option of the SDK. The other values here go over it.
    ///
    /// The agent sets the tools, the streaming, the hooks and the permissions itself. Tools of the SDK and other hooks that you set
    /// here stay.
    #[must_use]
    pub fn with_session(
        mut self,
        change: impl Fn(&mut CreateSessionOptions) + Send + Sync + 'static,
    ) -> Self {
        self.session = Some(Arc::new(change));
        self
    }

    /// Puts the values that are set into the options of the SDK.
    pub(crate) fn put_into(&self, session: &mut CreateSessionOptions) {
        if let Some(change) = &self.session {
            change(session);
        }
        over(&mut session.model, self.model.as_ref());
        over(&mut session.system_message, self.system_message.as_ref());
        over(
            &mut session.working_directory,
            self.working_directory.as_ref(),
        );
        if let Some(servers) = &self.mcp_servers {
            session.mcp.servers = Some(servers.clone().into_iter().collect());
        }
        if let Some(provider) = &self.provider {
            session.inference.default_provider = Some(Some(provider.name.clone()));
            session.inference.providers = Some(vec![provider.clone()]);
            // Only without the models of GitHub, a model name leads to this service.
            let mut github = CapiSessionOptions::default();
            github.enabled = Some(false);
            session.github.capi = Some(github);
        }
        let directories = &mut session.instructions.directories;
        over(directories, self.instruction_directories.as_ref());
        over(
            &mut session.skills.directories,
            self.skill_directories.as_ref(),
        );
        over(
            &mut session.skills.disabled_skills,
            self.disabled_skills.as_ref(),
        );
        let file_hooks = &mut session.hooks.enable_repository_hooks;
        over(file_hooks, self.enable_file_hooks.as_ref());
    }
}

fn over<T: Clone>(old: &mut Option<T>, new: Option<&T>) {
    if new.is_some() {
        *old = new.cloned();
    }
}

/// A server or a service can have a key, so only names are shown.
impl fmt::Debug for CopilotOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self {
            model,
            timeout,
            response_format,
            system_message,
            working_directory,
            mcp_servers,
            provider,
            instruction_directories,
            skill_directories,
            disabled_skills,
            enable_file_hooks,
            on_permission_request,
            on_pre_tool_use,
            session,
        } = self;
        let servers = mcp_servers.as_ref().map(BTreeMap::keys);
        f.debug_struct("CopilotOptions")
            .field("model", model)
            .field("timeout", timeout)
            .field("response_format", response_format)
            .field("system_message", system_message)
            .field("working_directory", working_directory)
            .field("mcp_servers", &servers)
            .field("provider", &provider.as_ref().map(|one| &one.name))
            .field("instruction_directories", instruction_directories)
            .field("skill_directories", skill_directories)
            .field("disabled_skills", disabled_skills)
            .field("enable_file_hooks", enable_file_hooks)
            .field("on_permission_request", &on_permission_request.is_some())
            .field("on_pre_tool_use", &on_pre_tool_use.is_some())
            .field("session", &session.is_some())
            .finish()
    }
}

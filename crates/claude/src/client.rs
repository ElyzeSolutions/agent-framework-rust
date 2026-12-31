//! A Claude Code program that the caller owns.

use std::fmt;
use std::sync::Arc;

use agent_framework_core::types::{JsonMap, Result};
use agent_framework_core::{IntoTools, Session, StateId, Tool};
use agent_framework_program::{ChildLauncher, Launcher};
use serde_json::{Value, json};
use tokio::sync::Mutex;

use crate::approvals::{Approvals, Decision};
use crate::callbacks::{
    ApprovalCallback, Hook, PermissionAnswer, PermissionCallback, PermissionQuestion,
};
use crate::command::{Start, command};
use crate::tools::{self, ToolServer, full_name};
use crate::wire::{Host, Link};
use crate::{ClaudeOptions, Skills, SystemPrompt};

/// Everything that a program of Claude Code needs.
#[derive(Clone)]
pub(crate) struct Setup {
    pub(crate) options: ClaudeOptions,
    pub(crate) tools: Vec<Tool>,
    pub(crate) approve: Option<ApprovalCallback>,
    pub(crate) permissions: Option<PermissionCallback>,
    pub(crate) hooks: Vec<Hook>,
    pub(crate) launcher: Arc<dyn Launcher>,
}

impl Setup {
    pub(crate) fn new(options: ClaudeOptions) -> Self {
        Self {
            options,
            tools: Vec::new(),
            approve: None,
            permissions: None,
            hooks: Vec::new(),
            launcher: Arc::new(ChildLauncher),
        }
    }

    /// Starts a program.
    ///
    /// `waits`: a call can wait for a person until the next run. `more`: tools of this run only.
    pub(crate) async fn open(
        &self,
        resume: Option<&str>,
        more: &[Tool],
        waits: bool,
        decision: Option<Decision>,
    ) -> Result<(Link, Arc<Approvals>)> {
        let mut all = self.tools.clone();
        agent_framework_core::join_tools(&mut all, more)?;
        tools::check(&all)?;
        let names: Vec<_> = all.iter().map(|tool| full_name(tool.name())).collect();
        // A callback decides at once, so nothing waits for it.
        let guarded = all
            .iter()
            .filter(|tool| self.approve.is_none() && tool.spec().needs_approval);
        let guarded = guarded.map(|tool| full_name(tool.name())).collect();
        let approvals = Arc::new(Approvals::new(guarded, decision));

        let mut hooks = self.hooks.clone();
        let mut permissions = self.permissions.clone();
        if waits {
            hooks.push(approvals.hook());
            permissions = permissions.or_else(|| Some(approvals.permissions()));
        }
        let start = Start {
            resume,
            tools: names,
            answers_questions: permissions.is_some(),
        };
        let command = command(&self.options, &start)?;
        let program = self.launcher.launch(command).await?;
        let host = Host {
            tools: ToolServer::new(all, self.approve.clone(), Arc::clone(&approvals)),
            hooks,
            permissions,
        };
        let hello = self.hello(&host);
        let mut link = Link::new(program, Arc::new(host), self.options.line_limit);
        match link.initialize(hello).await {
            Ok(()) => Ok((link, approvals)),
            Err(error) => {
                link.close().await;
                Err(error)
            }
        }
    }

    /// The first message.
    fn hello(&self, host: &Host) -> JsonMap {
        let mut hello = JsonMap::from_iter([
            ("subtype".to_owned(), "initialize".into()),
            ("hooks".to_owned(), host.hooks_json()),
        ]);
        let options = &self.options;
        if !options.agents.is_empty() {
            hello.insert("agents".to_owned(), options.agents.clone().into());
        }
        if let Some(SystemPrompt::Preset {
            exclude_dynamic_sections: Some(exclude),
            ..
        }) = options.system_prompt
        {
            hello.insert("excludeDynamicSections".to_owned(), exclude.into());
        }
        if let Some(Skills::Named(names)) = &options.skills {
            hello.insert("skills".to_owned(), names.clone().into());
        }
        hello
    }
}

/// One Claude Code program with one conversation, for an agent that must not start its own programs.
///
/// Give it to an agent with [`ClaudeAgentBuilder::client`](crate::ClaudeAgentBuilder::client). It starts with the first run and lives
/// until [`disconnect`](Self::disconnect) or until its last copy is gone. It belongs to the session of its first run.
#[derive(Clone)]
pub struct ClaudeClient(pub(crate) Arc<Shared>);

pub(crate) struct Shared {
    pub(crate) setup: Setup,
    /// One run at a time.
    pub(crate) state: Mutex<State>,
    /// Names the one conversation.
    pub(crate) conversation: StateId,
}

#[derive(Default)]
pub(crate) struct State {
    pub(crate) link: Option<Link>,
    pub(crate) session: Option<Session>,
}

impl ClaudeClient {
    /// A client that is not connected yet.
    #[must_use]
    pub fn new(options: ClaudeOptions) -> Self {
        Self::from_setup(Setup::new(options))
    }

    fn from_setup(setup: Setup) -> Self {
        Self(Arc::new(Shared {
            setup,
            state: Mutex::default(),
            conversation: StateId::new(),
        }))
    }

    /// The same settings in a new client. A copy can hold the old one.
    fn change(self, change: impl FnOnce(&mut Setup)) -> Self {
        let mut setup = self.0.setup.clone();
        change(&mut setup);
        Self::from_setup(setup)
    }

    /// Tools of the framework that Claude can call. Call this before the first run, as each method that gives back a client.
    #[must_use]
    pub fn tools(self, tools: impl IntoTools) -> Self {
        self.change(|setup| setup.tools.extend(tools.into_tools()))
    }

    /// Decides about calls of tools that need an approval. Without it, they are refused.
    #[must_use]
    pub fn on_function_approval<F, B>(self, decide: F) -> Self
    where
        F: Fn(agent_framework_core::types::FunctionCall) -> B + Send + Sync + 'static,
        B: Future<Output = Result<bool>> + Send + 'static,
    {
        self.change(|setup| setup.approve = Some(Arc::new(move |call| Box::pin(decide(call)))))
    }

    /// Answers the questions of Claude Code.
    #[must_use]
    pub fn can_use_tool<F, B>(self, decide: F) -> Self
    where
        F: Fn(PermissionQuestion) -> B + Send + Sync + 'static,
        B: Future<Output = Result<PermissionAnswer>> + Send + 'static,
    {
        self.change(|setup| {
            setup.permissions = Some(Arc::new(move |question| Box::pin(decide(question))));
        })
    }

    /// Adds a function that Claude Code calls at an event.
    #[must_use]
    pub fn hook(self, hook: Hook) -> Self {
        self.change(|setup| setup.hooks.push(hook))
    }

    /// Another way to start the program, for example a fake one in a test.
    #[must_use]
    pub fn launcher(self, launcher: impl Launcher + 'static) -> Self {
        self.change(|setup| setup.launcher = Arc::new(launcher))
    }

    /// The settings.
    #[must_use]
    pub fn options(&self) -> &ClaudeOptions {
        &self.0.setup.options
    }

    /// Ends the program in order. The next run starts a new one with the same conversation.
    pub async fn disconnect(&self) {
        let link = self.0.state.lock().await.link.take();
        if let Some(link) = link {
            link.close().await;
        }
    }
}

impl fmt::Debug for ClaudeClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ClaudeClient")
            .field("options", &self.0.setup.options)
            .field("tools", &self.0.setup.tools)
            .finish_non_exhaustive()
    }
}

/// Changes a program that runs already.
pub(crate) async fn change(link: &mut Link, model: Option<&str>, mode: Option<&str>) -> Result<()> {
    if let Some(model) = model {
        let request: Value = json!({ "subtype": "set_model", "model": model });
        link.request(request).await?;
    }
    if let Some(mode) = mode {
        let request: Value = json!({ "subtype": "set_permission_mode", "mode": mode });
        link.request(request).await?;
    }
    Ok(())
}

/// Takes back what [`change`] did, so that the next run has the model and the rights of the settings.
///
/// Claude Code does not tell which mode it had. Without a mode in the settings it gets `default`, which asks.
pub(crate) async fn restore(
    link: &mut Link,
    options: &ClaudeOptions,
    has_model: bool,
    has_mode: bool,
) -> Result<()> {
    if has_mode {
        let mode = options.permission_mode.as_deref().unwrap_or("default");
        change(link, None, Some(mode)).await?;
    }
    if has_model {
        // Without a name, Claude Code takes its usual model.
        let request = json!({ "subtype": "set_model", "model": options.model });
        link.request(request).await?;
    }
    Ok(())
}

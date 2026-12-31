//! The options of one conversation for the SDK.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use agent_framework_core::types::Result;
use copilot_sdk::{
    CreateSessionOptions, ResumeSessionCanvasOptions, ResumeSessionOptions,
    ResumeWorkingDirectoryTrust, SessionFilesystemOptions, SessionInstructionOptions,
    WorkingDirectoryTrust,
};

use crate::CopilotOptions;
use crate::agent::Parts;
use crate::desk::{Desk, Guard, Permissions};
use crate::hooks::Hooks;
use crate::tools::definitions;

/// The options for a new conversation. The ones of the run go over the ones of the agent.
pub(crate) fn create(
    agent: &Parts,
    run: &CopilotOptions,
    model: Option<String>,
    is_streamed: bool,
    desk: &Arc<Desk>,
) -> Result<CreateSessionOptions> {
    let mut options = CreateSessionOptions::default();
    agent.options.put_into(&mut options);
    run.put_into(&mut options);
    if model.is_some() {
        options.model = model;
    }
    options.events.streaming = Some(is_streamed);
    if !desk.tools.is_empty() {
        let own = options.tools.definitions.get_or_insert_default();
        own.extend(definitions(desk)?);
    }
    if options.hooks.enable_repository_hooks.is_none() {
        options.hooks.enable_repository_hooks = Some(false);
        warn_about_file_hooks(agent, options.working_directory.as_deref());
    }
    let pre_tool_use = run
        .on_pre_tool_use
        .clone()
        .or_else(|| agent.options.on_pre_tool_use.clone());
    let handlers = options.hooks.handlers.take();
    options.hooks.handlers = hooks(desk, handlers, pre_tool_use);
    options.permissions.on_request = Some(Arc::new(Permissions(Arc::clone(desk))));
    Ok(options)
}

type Handlers = Option<Arc<dyn copilot_sdk::hooks::SessionHooks>>;

fn hooks(
    desk: &Arc<Desk>,
    handlers: Handlers,
    pre_tool_use: Option<crate::callbacks::PreToolUseCallback>,
) -> Handlers {
    let needs_approval = desk.tools.iter().filter(|tool| tool.spec().needs_approval);
    let mut guarded: Vec<_> = needs_approval.map(|tool| tool.name().to_owned()).collect();
    if pre_tool_use.is_some() && !guarded.is_empty() {
        guarded.sort_unstable();
        // Safe in a log: `join` gives the names of tools.
        tracing::warn!(
            "Custom session hooks are configured, so {} approval-required tool(s) ({}) will not be automatically gated by GitHubCopilotAgent. The custom hooks are responsible for enforcing approval (for example, by returning a 'deny' or 'ask' decision).",
            guarded.len(),
            guarded.join(", ")
        );
    }
    if !matches!(desk.guard, Guard::Person) {
        guarded.clear();
    }
    if pre_tool_use.is_none() && guarded.is_empty() {
        return handlers;
    }
    Some(Arc::new(Hooks {
        handlers,
        pre_tool_use,
        guarded,
        desk: Arc::clone(desk),
    }))
}

/// Says one time that hooks in the working folder do not run. Without it, nobody would know why.
fn warn_about_file_hooks(agent: &Parts, folder: Option<&Path>) {
    if agent.warned_about_hooks.load(Ordering::Relaxed) {
        return;
    }
    let client = agent.clients.client().map(|client| client.cwd().clone());
    let program = || agent.clients.options()?.folder.clone();
    let folder = folder
        .map(Path::to_path_buf)
        .or(client)
        .or_else(program)
        .unwrap_or_else(|| PathBuf::from("."));
    let hooks = folder.join(".github").join("hooks");
    let has_hooks = hooks
        .read_dir()
        .is_ok_and(|mut files| files.next().is_some());
    if has_hooks && !agent.warned_about_hooks.swap(true, Ordering::Relaxed) {
        // Safe in a log: `hooks` is a folder that the program chose.
        tracing::warn!(
            "Not loading the file hooks defined in '{}': GitHubCopilotAgent leaves enable_file_hooks off so a session behaves the same way in every working directory. Set enable_file_hooks to true in the options of the agent or of a run to run them.",
            hooks.display()
        );
    }
}

/// The same options for a conversation that exists. What only a new one can have is left out: its name, its id, and where it runs.
pub(crate) fn resume(id: &str, options: CreateSessionOptions) -> ResumeSessionOptions {
    let mut resume = ResumeSessionOptions::new(id.into());
    resume.model = options.model;
    resume.client_name = options.client_name;
    resume.system_message = options.system_message;
    resume.diagnostics = options.diagnostics;
    resume.working_directory = options.working_directory;
    resume.system_message_transform = options.system_message_transform;
    resume.inference = options.inference;
    resume.policy = options.policy;
    resume.events = options.events;
    resume.interaction = options.interaction;
    resume.tools = options.tools;
    let mut canvases = ResumeSessionCanvasOptions::default();
    canvases.definitions = options.canvases.definitions;
    canvases.handler = options.canvases.handler;
    canvases.request_renderer = options.canvases.request_renderer;
    canvases.provider = options.canvases.provider;
    resume.canvases = canvases;
    resume.extensions = options.extensions;
    resume.agents = options.agents;
    resume.skills = options.skills;
    resume.mcp = options.mcp;
    resume.config_directory = options.config_directory;
    resume.enable_config_discovery = options.enable_config_discovery;
    resume.session_lifecycle_mode = options.session_lifecycle_mode;
    resume.extension_sources = options.extension_sources;
    resume.extension_paths = options.extension_paths;
    resume.state = options.state;
    let mut instructions = SessionInstructionOptions::default();
    instructions.organization_text = options.instructions.organization_text;
    instructions.on_demand_discovery = options.instructions.on_demand_discovery;
    instructions.include_additional_directories =
        options.instructions.include_additional_directories;
    instructions.directories = options.instructions.directories;
    instructions.skip_custom_instructions = options.instructions.skip_custom_instructions;
    resume.instructions = instructions;
    resume.hooks = options.hooks;
    resume.git = options.git;
    resume.github = options.github;
    resume.plugins = options.plugins;
    resume.permissions = options.permissions;
    let mut filesystem = SessionFilesystemOptions::default();
    let trust = options.filesystem.trust_working_directory;
    filesystem.trust_working_directory = trust.and_then(|trust| match trust {
        WorkingDirectoryTrust::Session => Some(ResumeWorkingDirectoryTrust::Session),
        // The profile of the user has it since the start of the conversation.
        WorkingDirectoryTrust::User => None,
    });
    filesystem.track_file_changes = options.filesystem.track_file_changes;
    filesystem.additional_directories = options.filesystem.additional_directories;
    resume.filesystem = filesystem;
    resume.execution = options.execution;
    resume.experiments = options.experiments;
    resume
}

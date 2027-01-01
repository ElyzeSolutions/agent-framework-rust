//! What a Claude Code program gets when it starts.

use std::collections::BTreeMap;
use std::fmt;
use std::path::PathBuf;

use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use serde_json::Value;

/// The text that tells Claude Code who it is.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum SystemPrompt {
    /// This text only.
    Text(String),
    /// The text of a file.
    File(PathBuf),
    /// The own text of Claude Code.
    Preset {
        /// More text at the end.
        append: Option<String>,
        /// Leaves out the parts that change, for example the folder. Then the cache of the service works better.
        exclude_dynamic_sections: Option<bool>,
    },
}

impl From<&str> for SystemPrompt {
    fn from(text: &str) -> Self {
        Self::Text(text.to_owned())
    }
}

impl From<String> for SystemPrompt {
    fn from(text: String) -> Self {
        Self::Text(text)
    }
}

/// How much Claude thinks before it answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Thinking {
    /// Claude decides.
    Adaptive,
    /// Not at all.
    Disabled,
    /// At most this number of tokens.
    Budget(u32),
}

/// The skills that Claude Code can use.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Skills {
    /// Each one that it finds.
    All,
    /// Only the ones with these names.
    Named(Vec<String>),
}

/// The settings of a Claude Code program. What is `None` or empty is left to Claude Code.
///
/// Other programs of this computer can read the command line of a program. So a secret of an MCP server belongs into
/// [`env`](Self::env), and the setting of the server names it as `${NAME}`.
#[derive(Clone, PartialEq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each one is an own switch of Claude Code"
)]
pub struct ClaudeOptions {
    /// The program. Without it, `claude` is searched in `PATH` and in the usual folders.
    pub cli_path: Option<PathBuf>,
    /// The folder where Claude Code works. The settings of a folder can start programs, so they count only when
    /// [`setting_sources`](Self::setting_sources) or [`skills`](Self::skills) say so.
    pub cwd: Option<PathBuf>,
    /// The model, for example `sonnet`.
    pub model: Option<String>,
    /// The model for the time when the first one has too much to do.
    pub fallback_model: Option<String>,
    /// What Claude Code may do without a question: `default`, `acceptEdits`, `plan`, `bypassPermissions` or `dontAsk`.
    pub permission_mode: Option<String>,
    /// The most rounds of a run. 0 is no limit.
    pub max_turns: Option<u32>,
    /// The most money of a run.
    pub max_budget_usd: Option<f64>,
    /// Who Claude Code is. Without it, it has no such text.
    pub system_prompt: Option<SystemPrompt>,
    /// The tools of Claude Code that exist in a run, for example `Read`. `None` is all, an empty list is none.
    pub built_in_tools: Option<Vec<String>>,
    /// Tools and rules that need no question, for example `Bash(git log:*)`.
    pub allowed_tools: Vec<String>,
    /// Tools and rules that are never allowed.
    pub disallowed_tools: Vec<String>,
    /// MCP servers that Claude Code connects to, by name, in the form of its own settings.
    pub mcp_servers: JsonMap,
    /// Only the servers of [`mcp_servers`](Self::mcp_servers), and none of the settings of the computer.
    pub strict_mcp_config: bool,
    /// The path of a file with settings, or the JSON itself.
    pub settings: Option<String>,
    /// How Claude Code locks up the commands that it runs. It does not go together with a file in [`settings`](Self::settings).
    pub sandbox: Option<JsonMap>,
    /// Where Claude Code reads settings: `user`, `project` or `local`. Without it, only `user` counts, and an empty list is none. `project`
    /// and `local` are files of the folder: their hooks start programs without a question, so add them only for a folder that you trust.
    pub setting_sources: Option<Vec<String>>,
    /// More folders that Claude Code can use.
    pub add_dirs: Vec<PathBuf>,
    /// Agents that Claude Code can call, by name, in the form of its own settings.
    pub agents: JsonMap,
    /// Folders of plugins.
    pub plugins: Vec<PathBuf>,
    /// Skills that Claude Code can use without a question. Without [`setting_sources`](Self::setting_sources), this also turns on the
    /// settings of the folder (`project`), which can start programs.
    pub skills: Option<Skills>,
    /// Functions of the service that are in a test phase.
    pub betas: Vec<String>,
    /// How much Claude thinks.
    pub thinking: Option<Thinking>,
    /// How hard Claude works: `low`, `medium`, `high` or `max`.
    pub effort: Option<String>,
    /// The JSON schema of the answer. [`structured_output`](crate::structured_output) reads the value.
    pub output_schema: Option<Value>,
    /// The number of tokens that Claude plans with.
    pub task_budget: Option<u32>,
    /// Claude Code can take back changes of files.
    pub enable_file_checkpointing: bool,
    /// A run that goes on with a conversation makes a copy of it.
    pub fork_session: bool,
    /// The messages also tell about hooks.
    pub include_hook_events: bool,
    /// The text of a message goes to Claude as it is. When it is off, Claude Code reads files for `@path` and runs commands that
    /// start with `/`, without a question. Turn it off only when each message comes from somebody that you trust.
    pub verbatim_prompts: bool,
    /// More variables of the environment.
    pub env: BTreeMap<String, String>,
    /// Gives Claude Code all variables of this process, also its secrets. When it is off, Claude Code gets the usual ones such as
    /// `PATH` and `HOME`, the ones for a proxy, and the ones that start with `ANTHROPIC_` or `CLAUDE_`.
    pub inherit_environment: bool,
    /// The most bytes of one message of Claude Code.
    pub line_limit: usize,
}

impl Default for ClaudeOptions {
    fn default() -> Self {
        Self {
            cli_path: None,
            cwd: None,
            model: None,
            fallback_model: None,
            permission_mode: None,
            max_turns: None,
            max_budget_usd: None,
            system_prompt: None,
            built_in_tools: None,
            allowed_tools: Vec::new(),
            disallowed_tools: Vec::new(),
            mcp_servers: JsonMap::new(),
            strict_mcp_config: false,
            settings: None,
            sandbox: None,
            setting_sources: None,
            add_dirs: Vec::new(),
            agents: JsonMap::new(),
            plugins: Vec::new(),
            skills: None,
            betas: Vec::new(),
            thinking: None,
            effort: None,
            output_schema: None,
            task_budget: None,
            enable_file_checkpointing: false,
            fork_session: false,
            include_hook_events: false,
            verbatim_prompts: true,
            env: BTreeMap::new(),
            inherit_environment: false,
            line_limit: 1024 * 1024,
        }
    }
}

impl ClaudeOptions {
    /// Tells in the log what a message can do when it is not verbatim.
    pub(crate) fn warn_when_not_verbatim(&self, source: &str) {
        if !self.verbatim_prompts {
            // Safe in a log: `source` is a text of this crate.
            tracing::warn!(
                "{source}. Claude Code will expand @path file mentions and run slash commands found in prompt text, bypassing tool permissions. Only use this when every prompt comes from a trusted source."
            );
        }
    }

    /// The settings with the sandbox in them.
    pub(crate) fn settings_value(&self) -> Result<Option<String>> {
        let Some(sandbox) = &self.sandbox else {
            return Ok(self.settings.clone());
        };
        let mut settings = match self.settings.as_deref().map(str::trim) {
            None => JsonMap::new(),
            // The text can hold a secret, so the error does not show it.
            Some(text) => serde_json::from_str(text).map_err(|_| {
                let text = "`sandbox` needs `settings` that are a JSON object. Put the sandbox into the file of the settings.";
                Error::new(ErrorKind::InvalidValue, text)
            })?,
        };
        match settings.get_mut("sandbox").and_then(Value::as_object_mut) {
            Some(known) => known.extend(sandbox.clone()),
            None => {
                settings.insert("sandbox".to_owned(), sandbox.clone().into());
            }
        }
        Ok(Some(Value::from(settings).to_string()))
    }
}

/// Settings, servers and variables can hold secrets, so only their names are here.
impl fmt::Debug for ClaudeOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        macro_rules! show {
            ($($name:ident)*) => {{
                // Without `..`, so that nobody forgets a new field.
                let Self { $($name,)* mcp_servers, settings, sandbox, agents, env } = self;
                f.debug_struct("ClaudeOptions")
                    $(.field(stringify!($name), $name))*
                    .field("mcp_servers", &mcp_servers.keys().collect::<Vec<_>>())
                    .field("has_settings", &settings.is_some())
                    .field("has_sandbox", &sandbox.is_some())
                    .field("agents", &agents.keys().collect::<Vec<_>>())
                    .field("env", &env.keys().collect::<Vec<_>>())
                    .finish()
            }};
        }
        show! {
            cli_path cwd model fallback_model permission_mode max_turns max_budget_usd system_prompt built_in_tools allowed_tools
            disallowed_tools strict_mcp_config setting_sources add_dirs plugins skills betas thinking effort output_schema
            task_budget enable_file_checkpointing fork_session include_hook_events verbatim_prompts inherit_environment line_limit
        }
    }
}

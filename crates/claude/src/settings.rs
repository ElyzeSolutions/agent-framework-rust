//! Settings from the environment.

use std::path::PathBuf;

use agent_framework_core::Settings;
use agent_framework_core::types::Result;

use crate::ClaudeOptions;

/// The settings that can come from a file or from the environment. The variables start with `CLAUDE_AGENT_`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ClaudeSettings {
    /// `CLAUDE_AGENT_CLI_PATH`
    pub cli_path: Option<PathBuf>,
    /// `CLAUDE_AGENT_MODEL`
    pub model: Option<String>,
    /// `CLAUDE_AGENT_CWD`
    pub cwd: Option<PathBuf>,
    /// `CLAUDE_AGENT_PERMISSION_MODE`
    pub permission_mode: Option<String>,
    /// `CLAUDE_AGENT_MAX_TURNS`
    pub max_turns: Option<u32>,
    /// `CLAUDE_AGENT_MAX_BUDGET_USD`
    pub max_budget_usd: Option<f64>,
}

impl ClaudeSettings {
    /// The start of each variable.
    pub const PREFIX: &'static str = "CLAUDE_AGENT_";

    /// Fills each value that is missing here. Make `settings` with [`PREFIX`](Self::PREFIX).
    ///
    /// # Errors
    ///
    /// A value is not a number.
    pub fn load(self, settings: &Settings) -> Result<Self> {
        let path = |name: &str, given: Option<PathBuf>| {
            given.or_else(|| settings.text(name).map(PathBuf::from))
        };
        Ok(Self {
            cli_path: path("cli_path", self.cli_path),
            model: settings.get("model", self.model)?,
            cwd: path("cwd", self.cwd),
            permission_mode: settings.get("permission_mode", self.permission_mode)?,
            max_turns: settings.get("max_turns", self.max_turns)?,
            max_budget_usd: settings.get("max_budget_usd", self.max_budget_usd)?,
        })
    }

    pub(crate) fn of(options: &ClaudeOptions) -> Self {
        Self {
            cli_path: options.cli_path.clone(),
            model: options.model.clone(),
            cwd: options.cwd.clone(),
            permission_mode: options.permission_mode.clone(),
            max_turns: options.max_turns,
            max_budget_usd: options.max_budget_usd,
        }
    }

    pub(crate) fn put_into(self, options: &mut ClaudeOptions) {
        options.cli_path = self.cli_path;
        options.model = self.model;
        options.cwd = self.cwd;
        options.permission_mode = self.permission_mode;
        options.max_turns = self.max_turns;
        options.max_budget_usd = self.max_budget_usd;
    }
}

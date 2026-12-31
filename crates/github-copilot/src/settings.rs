//! Settings from the environment.

use std::path::PathBuf;

use agent_framework_core::Settings;
use agent_framework_core::types::Result;

/// The settings that can come from a file or from the environment. The variables start with `GITHUB_COPILOT_`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GitHubCopilotSettings {
    /// `GITHUB_COPILOT_CLI_PATH`: the program.
    pub cli_path: Option<PathBuf>,
    /// `GITHUB_COPILOT_MODEL`
    pub model: Option<String>,
    /// `GITHUB_COPILOT_TIMEOUT`: how many seconds a whole answer can take.
    pub timeout: Option<f64>,
    /// `GITHUB_COPILOT_LOG_LEVEL`: how much the program writes into its log.
    pub log_level: Option<String>,
    /// `GITHUB_COPILOT_BASE_DIRECTORY`: where the program keeps its conversations. The default is `~/.copilot`.
    pub base_directory: Option<PathBuf>,
    /// `GITHUB_COPILOT_TELEMETRY`: a JSON object with the fields of [`TelemetryConfig`](copilot_sdk::TelemetryConfig).
    pub telemetry: Option<String>,
}

impl GitHubCopilotSettings {
    /// The start of each variable.
    pub const PREFIX: &'static str = "GITHUB_COPILOT_";

    /// The names of the variables without the prefix.
    pub(crate) const NAMES: [&'static str; 6] = [
        "CLI_PATH",
        "MODEL",
        "TIMEOUT",
        "LOG_LEVEL",
        "BASE_DIRECTORY",
        "TELEMETRY",
    ];

    /// Fills each value that is missing here. Make `settings` with [`PREFIX`](Self::PREFIX).
    ///
    /// # Errors
    ///
    /// The timeout is not a number.
    pub fn load(self, settings: &Settings) -> Result<Self> {
        let path = |name: &str, given: Option<PathBuf>| {
            let path = given.or_else(|| settings.text(name).map(PathBuf::from));
            path.filter(|path| !path.as_os_str().is_empty())
        };
        Ok(Self {
            cli_path: path("cli_path", self.cli_path),
            model: settings.get("model", self.model)?,
            timeout: settings.get("timeout", self.timeout)?,
            log_level: settings.get("log_level", self.log_level)?,
            base_directory: path("base_directory", self.base_directory),
            telemetry: settings.get("telemetry", self.telemetry)?,
        })
    }
}

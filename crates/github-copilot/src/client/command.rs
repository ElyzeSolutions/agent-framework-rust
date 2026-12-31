//! How the GitHub Copilot program starts.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fmt;
use std::path::PathBuf;

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_program::{ProgramCommand, find, variables};
use copilot_sdk::TelemetryConfig;

use crate::{GitHubCopilotSettings, telemetry};

/// The settings of the program that the agent starts. A program of the caller has its own.
#[derive(Clone, Default)]
pub struct ProgramOptions {
    /// The file of the program. Without it, the agent looks for `copilot` in `PATH` and in the usual folders.
    pub cli_path: Option<PathBuf>,
    /// How much the program writes into its log, for example `debug`.
    pub log_level: Option<String>,
    /// Where the program keeps its conversations and settings. The default is `~/.copilot`.
    pub base_directory: Option<PathBuf>,
    /// Where the program sends its `OpenTelemetry` data.
    pub telemetry: Option<TelemetryConfig>,
    /// The folder where the program starts.
    pub folder: Option<PathBuf>,
    /// More variables of the environment.
    pub env: BTreeMap<String, String>,
    /// The program gets the whole environment of this process. The default is no: then it gets what most programs need, and the
    /// variables for its sign-in (`COPILOT_*`, `GH_*`, `GITHUB_*`).
    pub inherit_environment: bool,
    /// The most bytes of one message of the program. The default is 64 MiB. A longer one ends the program.
    pub max_message_bytes: Option<usize>,
}

impl fmt::Debug for ProgramOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProgramOptions")
            .field("cli_path", &self.cli_path)
            .field("log_level", &self.log_level)
            .field("base_directory", &self.base_directory)
            .field("telemetry", &self.telemetry.is_some())
            .field("folder", &self.folder)
            .field("env", &self.env.keys().collect::<Vec<_>>())
            .field("inherit_environment", &self.inherit_environment)
            .field("max_message_bytes", &self.max_message_bytes)
            .finish()
    }
}

/// Where the ways to install the program put it, below the home folder.
const HOME_FOLDERS: [&str; 4] = [
    ".local/bin",
    ".npm-global/bin",
    "node_modules/.bin",
    ".yarn/bin",
];

/// Variables of the program, with its sign-in.
const OWN: [&str; 3] = ["COPILOT_", "GH_", "GITHUB_"];

/// Where the program finds its files, the key store of the system, and the certificates of a company.
const NEEDED: [&str; 9] = [
    "DBUS_SESSION_BUS_ADDRESS",
    "NODE_USE_SYSTEM_CA",
    "SSL_CERT_DIR",
    "SSL_CERT_FILE",
    "XDG_CACHE_HOME",
    "XDG_CONFIG_HOME",
    "XDG_DATA_HOME",
    "XDG_RUNTIME_DIR",
    "XDG_STATE_HOME",
];

pub(super) fn command(options: &ProgramOptions) -> Result<ProgramCommand> {
    let found = || {
        find("copilot", &HOME_FOLDERS).ok_or_else(|| {
            let text = "GitHub Copilot CLI not found. Install it, for example with `npm install -g @github/copilot`, or give its place in `cli_path`.";
            Error::new(ErrorKind::Agent, text)
        })
    };
    let mut command = ProgramCommand::new(options.cli_path.clone().map_or_else(found, Ok)?);
    let arguments = ["--server", "--stdio", "--no-auto-update"];
    command.arguments = arguments.map(str::to_owned).into();
    if let Some(level) = &options.log_level {
        command
            .arguments
            .extend(["--log-level".to_owned(), level.clone()]);
    }
    command.environment = environment(options);
    command.folder.clone_from(&options.folder);
    Ok(command)
}

fn environment(options: &ProgramOptions) -> BTreeMap<String, OsString> {
    let mut all = variables(|name| options.inherit_environment || is_needed(name));
    if let Some(folder) = &options.base_directory {
        all.insert("COPILOT_HOME".into(), folder.into());
    }
    if let Some(config) = &options.telemetry {
        telemetry::put_into(config, &mut all);
    }
    let own = options.env.iter();
    all.extend(own.map(|(name, value)| (name.clone(), value.into())));
    if let Some(folder) = &options.folder {
        all.insert("PWD".into(), folder.into());
    }
    all
}

fn is_needed(name: &str) -> bool {
    let is_setting = |rest| GitHubCopilotSettings::NAMES.contains(&rest);
    NEEDED.contains(&name)
        || (OWN.iter().any(|start| name.starts_with(start))
            // These are the settings of the agent in this process.
            && !name
                .strip_prefix(GitHubCopilotSettings::PREFIX)
                .is_some_and(is_setting))
}

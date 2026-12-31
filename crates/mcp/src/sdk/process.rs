//! An MCP server that runs as a child process.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fmt;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;

use agent_framework_core::BoxFuture;
use rmcp::transport::TokioChildProcess;
use tokio::process::Command;

use crate::McpError;
use crate::link::{LinkSetup, McpConnector, McpLink, Target};

/// What a process gets of the environment of this program. It is the list of the SDK for Python.
#[cfg(not(windows))]
const USUAL_VARIABLES: [&str; 6] = ["HOME", "LOGNAME", "PATH", "SHELL", "TERM", "USER"];
#[cfg(windows)]
const USUAL_VARIABLES: [&str; 12] = [
    "APPDATA",
    "HOMEDRIVE",
    "HOMEPATH",
    "LOCALAPPDATA",
    "PATH",
    "PATHEXT",
    "PROCESSOR_ARCHITECTURE",
    "SYSTEMDRIVE",
    "SYSTEMROOT",
    "TEMP",
    "USERNAME",
    "USERPROFILE",
];

/// The command that starts an MCP server.
///
/// An argument or a variable can be a secret. So `Debug`, [`Target`] and the errors show the program, the number of its arguments and the
/// names of the variables, and no value.
#[derive(Clone, Default)]
pub struct ServerCommand {
    program: OsString,
    arguments: Vec<OsString>,
    environment: BTreeMap<String, String>,
    inherits_all: bool,
    folder: Option<PathBuf>,
}

impl ServerCommand {
    /// A program, for example `npx`.
    #[must_use]
    pub fn new(program: impl Into<OsString>) -> Self {
        Self {
            program: program.into(),
            ..Self::default()
        }
    }

    /// Adds an argument. Other programs on the same computer can see the arguments, so give a secret to the server with
    /// [`env`](Self::env).
    #[must_use]
    pub fn arg(mut self, argument: impl Into<OsString>) -> Self {
        self.arguments.push(argument.into());
        self
    }

    /// Adds arguments.
    #[must_use]
    pub fn args<A: Into<OsString>>(mut self, arguments: impl IntoIterator<Item = A>) -> Self {
        self.arguments.extend(arguments.into_iter().map(Into::into));
        self
    }

    /// Sets a variable of the environment.
    ///
    /// Of the environment of this program, the process gets only what most programs need, for example `PATH` and `HOME`. So a server
    /// does not see the secrets of this program.
    #[must_use]
    pub fn env(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.environment.insert(name.into(), value.into());
        self
    }

    /// Gives the process all variables of this program, also its secrets. Use it only for a server that you trust.
    #[must_use]
    pub const fn inherit_environment(mut self) -> Self {
        self.inherits_all = true;
        self
    }

    /// Chooses the folder where the process starts.
    #[must_use]
    pub fn current_dir(mut self, folder: impl Into<PathBuf>) -> Self {
        self.folder = Some(folder.into());
        self
    }

    fn command(&self) -> Command {
        let mut command = Command::new(&self.program);
        command.args(&self.arguments);
        if !self.inherits_all {
            command.env_clear();
            for name in USUAL_VARIABLES {
                // A value that starts so is a function of a shell. An old shell runs it.
                let value = std::env::var_os(name);
                let value = value.filter(|value| !value.to_string_lossy().starts_with("()"));
                if let Some(value) = value {
                    command.env(name, value);
                }
            }
        }
        command.envs(&self.environment);
        if let Some(folder) = &self.folder {
            command.current_dir(folder);
        }
        command
    }
}

/// The program and the number of its arguments, for messages.
impl fmt::Display for ServerCommand {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let program = self.program.to_string_lossy();
        match self.arguments.len() {
            0 => write!(f, "{program}"),
            1 => write!(f, "{program} (1 argument)"),
            count => write!(f, "{program} ({count} arguments)"),
        }
    }
}

impl fmt::Debug for ServerCommand {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ServerCommand")
            .field("program", &self.program)
            .field("arguments", &self.arguments.len())
            .field("environment", &self.environment.keys().collect::<Vec<_>>())
            .field("inherits_all", &self.inherits_all)
            .field("folder", &self.folder)
            .finish()
    }
}

pub(crate) struct ProcessConnector {
    command: ServerCommand,
    target: Target,
}

impl ProcessConnector {
    pub(crate) fn new(command: ServerCommand) -> Self {
        let target = Target::Process {
            command: command.to_string(),
        };
        Self { command, target }
    }

    async fn open(&self, setup: LinkSetup) -> Result<Arc<dyn McpLink>, McpError> {
        let builder = TokioChildProcess::builder(self.command.command())
            .stderr(Stdio::inherit())
            // The SDK does not accept zero.
            .max_line_length(setup.max_response_bytes.max(1));
        let (process, _) = builder
            .spawn()
            .map_err(|error| McpError::NotStarted(error.into()))?;
        super::open(process, &setup).await
    }
}

impl McpConnector for ProcessConnector {
    fn target(&self) -> &Target {
        &self.target
    }

    fn connect(&self, setup: LinkSetup) -> BoxFuture<'_, Result<Arc<dyn McpLink>, McpError>> {
        Box::pin(self.open(setup))
    }
}

//! Tells the model which shell it has, so it does not write commands for another one.

mod texts;

use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use agent_framework_core::types::{Error, Result as AgentResult};
use agent_framework_core::{BoxFuture, ContextProvider, StateId, Turn};

use super::{ShellError, ShellExecutor, ShellResult};

pub use texts::default_instructions;

/// A version is short. A program that writes more does not fill the instructions.
const VERSION_LETTERS: usize = 200;
/// The longest path of Linux.
const PATH_LETTERS: usize = 4096;

const POWERSHELL_PROBE: &str = "Write-Output (\"VERSION=\" + $PSVersionTable.PSVersion.ToString()); \
    Write-Output (\"CWD=\" + (Get-Location).Path); \
    Write-Output (\"OS=\" + [System.Runtime.InteropServices.RuntimeInformation]::OSDescription)";
// `printf` and not `echo`: some shells change `\n` in a path.
const POSIX_PROBE: &str = "echo \"VERSION=${BASH_VERSION:-${ZSH_VERSION:-unknown}}\"; printf 'CWD=%s\\n' \"$(pwd)\"; \
    printf 'OS=%s\\n' \"$(uname -srm)\"";

/// The language of a shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ShellFamily {
    /// `sh`, `bash`, `zsh` and others.
    Posix,
    /// `pwsh` and `powershell`.
    PowerShell,
}

impl ShellFamily {
    /// The usual one of the system of this program.
    #[must_use]
    pub const fn of_this_system() -> Self {
        if cfg!(windows) {
            Self::PowerShell
        } else {
            Self::Posix
        }
    }
}

/// What a shell said about itself.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ShellEnvironment {
    /// The language of the shell.
    pub family: ShellFamily,
    /// The system where the commands run. For a container this is the system of the container.
    pub os_description: String,
    /// The version, when the shell says it.
    pub shell_version: Option<String>,
    /// The working directory. It is empty when the shell does not say it.
    pub working_directory: String,
    /// The programs that were looked for, in their order. A program without a version is not there, or it did not answer.
    pub tool_versions: Vec<(String, Option<String>)>,
}

impl ShellEnvironment {
    /// What a shell said about itself.
    #[must_use]
    pub fn new(
        family: ShellFamily,
        os_description: impl Into<String>,
        shell_version: Option<String>,
        working_directory: impl Into<String>,
        tool_versions: Vec<(String, Option<String>)>,
    ) -> Self {
        Self {
            family,
            os_description: os_description.into(),
            shell_version,
            working_directory: working_directory.into(),
            tool_versions,
        }
    }

    /// The version of a program. Upper and lower case are the same.
    #[must_use]
    pub fn tool_version(&self, name: &str) -> Option<&str> {
        let tool = self
            .tool_versions
            .iter()
            .find(|(tool, _)| is_same(tool, name));
        tool?.1.as_deref()
    }
}

type Formatter = dyn Fn(&ShellEnvironment) -> String + Send + Sync;

/// What [`ShellEnvironmentProvider`] asks.
#[derive(Clone)]
pub struct ShellEnvironmentOptions {
    /// The programs whose version the model gets. A name can have letters, numbers, `.`, `_` and `-`. Another one counts as missing.
    pub tools: Vec<String>,
    /// The language of the shell. Without it the executor says it.
    pub family: Option<ShellFamily>,
    /// The time for each question.
    pub timeout: Duration,
    /// Makes the instructions. Without it [`default_instructions`] does.
    pub formatter: Option<Arc<Formatter>>,
}

impl Default for ShellEnvironmentOptions {
    /// `git`, `node`, `python` and `docker`, and 5 seconds for each question.
    fn default() -> Self {
        Self {
            tools: ["git", "node", "python", "docker"]
                .map(str::to_owned)
                .into(),
            family: None,
            timeout: Duration::from_secs(5),
            formatter: None,
        }
    }
}

impl fmt::Debug for ShellEnvironmentOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ShellEnvironmentOptions")
            .field("tools", &self.tools)
            .field("family", &self.family)
            .field("timeout", &self.timeout)
            .finish_non_exhaustive()
    }
}

/// Adds instructions about the shell: its language, its version, the system, the working directory and the programs.
///
/// It asks the shell once, in the first run, and keeps the answers. It adds no tool. A question without an answer only leaves its part out,
/// but a shell that does not work at all is an error, and the next run asks again.
///
/// The answers come from the place where the commands run, and they go into the instructions. So the programs there must be ones that you
/// trust as much as the instructions.
pub struct ShellEnvironmentProvider {
    id: Arc<str>,
    executor: Arc<dyn ShellExecutor>,
    options: ShellEnvironmentOptions,
    /// Held while somebody asks, so runs at the same time share the answers.
    asking: tokio::sync::Mutex<()>,
    known: Mutex<Option<Arc<ShellEnvironment>>>,
}

impl ShellEnvironmentProvider {
    /// The usual id of the provider.
    pub const ID: &'static str = "shell_environment";

    /// A provider for the shell that the tools of the agent use.
    pub fn new(executor: Arc<dyn ShellExecutor>, options: ShellEnvironmentOptions) -> Self {
        Self {
            id: Self::ID.into(),
            executor,
            options,
            asking: tokio::sync::Mutex::default(),
            known: Mutex::default(),
        }
    }

    /// Sets the id.
    #[must_use]
    pub fn with_id(mut self, id: impl Into<Arc<str>>) -> Self {
        self.id = id.into();
        self
    }

    /// The last answers, when there are some.
    #[must_use]
    pub fn current(&self) -> Option<Arc<ShellEnvironment>> {
        self.known
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Asks the shell again, for example after the agent installed a program.
    ///
    /// # Errors
    ///
    /// The shell does not start or does not work.
    pub async fn refresh(&self) -> Result<Arc<ShellEnvironment>, ShellError> {
        let _asking = self.asking.lock().await;
        self.ask().await
    }

    /// The answers. It asks the shell only when there are none.
    ///
    /// # Errors
    ///
    /// The shell does not start or does not work.
    pub async fn environment(&self) -> Result<Arc<ShellEnvironment>, ShellError> {
        if let Some(known) = self.current() {
            return Ok(known);
        }
        let _asking = self.asking.lock().await;
        // Another run can have asked during the wait.
        match self.current() {
            Some(known) => Ok(known),
            None => self.ask().await,
        }
    }

    async fn ask(&self) -> Result<Arc<ShellEnvironment>, ShellError> {
        let family = self
            .options
            .family
            .unwrap_or_else(|| self.executor.family());
        self.executor.start().await?;
        let probe = match family {
            ShellFamily::PowerShell => POWERSHELL_PROBE,
            ShellFamily::Posix => POSIX_PROBE,
        };
        let answer = self.probe(probe).await?;
        let answer = answer.map_or_else(String::new, |answer| answer.stdout);
        let field = |name: &str, letters| {
            let values = lines(&answer).filter_map(|line| line.strip_prefix(name));
            let value = values.last().map(|value| clean(value, letters));
            value.filter(|value| !value.is_empty())
        };
        let version = field("VERSION=", VERSION_LETTERS);
        let mut environment = ShellEnvironment {
            family,
            os_description: field("OS=", VERSION_LETTERS).unwrap_or_else(this_system),
            shell_version: version.filter(|version| version != "unknown"),
            working_directory: field("CWD=", PATH_LETTERS).unwrap_or_default(),
            tool_versions: Vec::new(),
        };
        for tool in &self.options.tools {
            let mut known = environment.tool_versions.iter();
            if !known.any(|(known, _)| is_same(known, tool)) {
                let version = self.version(tool).await?;
                environment.tool_versions.push((tool.clone(), version));
            }
        }
        let environment = Arc::new(environment);
        let mut known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
        *known = Some(Arc::clone(&environment));
        Ok(environment)
    }

    async fn version(&self, tool: &str) -> Result<Option<String>, ShellError> {
        // The name goes into a command, so it must not have any letter that means something to a shell.
        let is_name = |letter: char| letter.is_ascii_alphanumeric() || "._-".contains(letter);
        if tool.is_empty() || !tool.chars().all(is_name) {
            return Ok(None);
        }
        let answer = self.probe(&format!("{tool} --version")).await?;
        let answer = answer.filter(|answer| answer.exit_code == 0 && !answer.timed_out);
        Ok(answer.and_then(|answer| {
            // Some programs write their version as an error.
            let lines = lines(&answer.stdout).chain(lines(&answer.stderr));
            let mut lines = lines.map(|line| clean(line, VERSION_LETTERS));
            lines.find(|line| !line.is_empty())
        }))
    }

    /// `None` when there is no answer to this question. Other questions can still have one.
    async fn probe(&self, command: &str) -> Result<Option<ShellResult>, ShellError> {
        match self.executor.run(command, Some(self.options.timeout)).await {
            Ok(result) => Ok(Some(result)),
            Err(
                ShellError::Rejected(_)
                | ShellError::Execution(_)
                | ShellError::Timeout(_)
                | ShellError::Io { .. },
            ) => Ok(None),
            Err(error) => Err(error),
        }
    }
}

impl fmt::Debug for ShellEnvironmentProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ShellEnvironmentProvider")
            .field("id", &self.id)
            .field("options", &self.options)
            .field("current", &self.current())
            .finish_non_exhaustive()
    }
}

impl ContextProvider for ShellEnvironmentProvider {
    fn id(&self) -> &str {
        &self.id
    }

    fn state_ids(&self) -> Vec<StateId> {
        self.executor.state_ids()
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, AgentResult<()>> {
        Box::pin(async move {
            let environment = self.environment().await.map_err(Error::other)?;
            turn.add_instructions(match &self.options.formatter {
                Some(formatter) => formatter(&environment),
                None => default_instructions(&environment),
            });
            Ok(())
        })
    }
}

fn is_same(left: &str, right: &str) -> bool {
    left.to_lowercase() == right.to_lowercase()
}

/// The lines with a text.
fn lines(text: &str) -> impl Iterator<Item = &str> {
    text.split(['\r', '\n'])
        .map(str::trim)
        .filter(|line| !line.is_empty())
}

/// Without letters that control a terminal, and not too long.
fn clean(text: &str, letters: usize) -> String {
    let text: String = text
        .chars()
        .filter(|letter| !letter.is_control())
        .take(letters)
        .collect();
    text.trim().to_owned()
}

/// The system of this program, for a shell that does not say its own.
fn this_system() -> String {
    let name = sysinfo::System::long_os_version();
    let name = name.unwrap_or_else(|| std::env::consts::OS.to_owned());
    format!("{} {}", name.trim(), std::env::consts::ARCH)
}

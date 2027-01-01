//! Commands on this computer.

mod describe;
mod log;

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fmt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use agent_framework_core::telemetry::{features, mark_feature_used};
use agent_framework_core::{BoxFuture, StateId, Tool};

use super::buffer::OutputLimits;
use super::executor::{
    CommandHook, ShellApproval, ShellExecutor, ShellFunction, admit, shell_function,
};
use super::host::{Host, ThisHost, Variables};
use super::policy::ShellPolicy;
use super::resolve::{Input, ShellCommand, is_cmd, is_powershell, resolve_shell};
use super::search::restrict_executable_search;
use super::session::{SessionOptions, ShellSession};
use super::stateless::{StatelessOptions, run_stateless};
use super::{ShellError, ShellFamily, ShellResult};
use log::Execution;

/// Whether the commands share a shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum ShellMode {
    /// One shell runs all commands, so the directory and variables stay. The tool belongs to one conversation of one person.
    #[default]
    Persistent,
    /// Each command has a shell of its own. Several conversations can share the tool.
    Stateless,
}

/// How [`LocalShellTool`] works.
#[derive(Clone)]
pub struct LocalShellOptions {
    /// One shell for all commands, or one for each.
    pub mode: ShellMode,
    /// The shell. Without it the variable `AGENT_FRAMEWORK_SHELL` counts, and then the usual shell of the system: `bash` or `sh`, and
    /// PowerShell on Windows.
    pub shell: Option<ShellCommand>,
    /// Where commands start. Without it they start in the directory of this process. It does not limit which files a command can reach.
    pub workdir: Option<PathBuf>,
    /// Lets a `cd` count for the next command too, although there is a [`Self::workdir`]. Else each command starts there again. When the
    /// directory is gone, the command does not run.
    pub keep_directory: bool,
    /// The names of the variables that the shell gets from this process, for example `PATH`, `HOME` and `LANG`.
    ///
    /// `None`, the default, is **all variables of this process, also keys and passwords**. Each command can read them, and its output goes to
    /// the model. With a list, `PATH` must be in it or in [`Self::env`] on Linux and macOS.
    /// PowerShell on Windows needs `SystemRoot`.
    pub inherit: Option<BTreeSet<String>>,
    /// More variables for the shell. They win over the inherited ones, and `None` as a value takes a variable away.
    pub env: BTreeMap<String, Option<String>>,
    /// The shell gets only the variables of [`Self::env`] and inherits none. On Linux and macOS `PATH` must be one of them.
    pub clean_env: bool,
    /// What can run at all. It filters texts and is no protection against an attack.
    pub policy: ShellPolicy,
    /// The time for each command. `None` is no limit.
    pub timeout: Option<Duration>,
    /// How much of each output is kept.
    pub limits: OutputLimits,
    /// Whether a person must approve each command. This is the real protection of this tool.
    pub approval: ShellApproval,
    /// Must be `true` for a shell without approval.
    pub acknowledge_unsafe: bool,
    /// Gets each command that runs, for an audit.
    pub on_command: Option<CommandHook>,
    /// The computer. Only a test needs another one.
    pub host: Arc<dyn Host>,
}

impl Default for LocalShellOptions {
    /// One shell for all commands, 30 seconds and 64 KiB for each output, and an approval for each command. The shell inherits all variables
    /// of this process.
    fn default() -> Self {
        Self {
            mode: ShellMode::default(),
            shell: None,
            workdir: None,
            keep_directory: false,
            inherit: None,
            env: BTreeMap::new(),
            clean_env: false,
            policy: ShellPolicy::new(),
            timeout: Some(LocalShellTool::DEFAULT_TIMEOUT),
            limits: OutputLimits::default(),
            approval: ShellApproval::Required,
            acknowledge_unsafe: false,
            on_command: None,
            host: Arc::new(ThisHost),
        }
    }
}

impl fmt::Debug for LocalShellOptions {
    /// Without the values of the variables: they can be secrets.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LocalShellOptions")
            .field("mode", &self.mode)
            .field("shell", &self.shell)
            .field("workdir", &self.workdir)
            .field("inherit", &self.inherit)
            .field("env", &self.env.keys())
            .field("clean_env", &self.clean_env)
            .field("timeout", &self.timeout)
            .field("limits", &self.limits)
            .field("approval", &self.approval)
            .finish_non_exhaustive()
    }
}

/// Runs commands on this computer with the rights of this process.
///
/// Nothing keeps a command away from your files and your network. A person should read each command first, which is the default. For
/// commands that nobody reads use [`DockerShellTool`](super::DockerShellTool).
///
/// **The shell inherits all variables of this process by default, also keys and passwords**, and a command can show them to the model. Name
/// the ones that it needs in [`LocalShellOptions::inherit`], or set [`LocalShellOptions::clean_env`] and give all in
/// [`LocalShellOptions::env`]:
///
/// ```
/// use agent_framework_tools::shell::{LocalShellOptions, LocalShellTool};
///
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let options = LocalShellOptions {
///     inherit: Some(["PATH", "HOME", "LANG"].map(str::to_owned).into()),
///     ..LocalShellOptions::default()
/// };
/// let tool = LocalShellTool::new(options)?;
/// # Ok(())
/// # }
/// ```
///
/// This keeps the values out of the variables only. A command can still read the files of the user, and on some systems the memory and the
/// start values of other processes.
///
/// When the tool is dropped, its shell and everything that it started end at once. [`ShellExecutor::close`] gives them time to end.
///
/// It writes two log lines for each command with the target `agent_framework.tools.shell`: `shell.policy` and `shell.execution`.
#[derive(Debug)]
pub struct LocalShellTool {
    options: LocalShellOptions,
    /// Checked at the start: it is a text and a full path.
    workdir: Option<String>,
    session_shell: Vec<String>,
    stateless_shell: Vec<String>,
    /// Held during a start and a close.
    lifecycle: tokio::sync::Mutex<()>,
    session: Mutex<Option<Arc<ShellSession>>>,
    /// Names what a session keeps between two commands.
    memory: StateId,
}

impl LocalShellTool {
    /// The time for a command when the options do not say something else.
    pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);

    /// Checks the options and looks for the shell. It does not start anything.
    ///
    /// # Errors
    ///
    /// There is no shell, or an option is wrong: a limit of 0, no full path in `PATH`, no approval without `acknowledge_unsafe`.
    pub fn new(options: LocalShellOptions) -> Result<Self, ShellError> {
        options.limits.check()?;
        if options.approval == ShellApproval::NotRequired && !options.acknowledge_unsafe {
            return Err(ShellError::Options(
                "A shell without approval has no protection: the model can run every command with the rights of this process, and \
                 ShellPolicy only filters texts. If you want that, set acknowledge_unsafe. For input that you do not trust, use \
                 DockerShellTool."
                    .to_owned(),
            ));
        }
        let workdir = match &options.workdir {
            Some(path) => Some(full_text(path)?),
            None => None,
        };
        let host = &*options.host;
        let shell = options.shell.as_ref();
        let stateless_shell = resolve_shell(shell, Input::Argument, host)?;
        let session_shell = match options.mode {
            ShellMode::Persistent => resolve_shell(shell, Input::Session, host)?,
            ShellMode::Stateless => Vec::new(),
        };
        let tool = Self {
            workdir,
            session_shell,
            stateless_shell,
            lifecycle: tokio::sync::Mutex::default(),
            session: Mutex::default(),
            memory: StateId::new(),
            options,
        };
        // A wrong `PATH` fails here and not in the first command. The variables are read again for each new shell.
        tool.variables()?;
        Ok(tool)
    }

    /// The tool for an agent.
    pub fn as_function(self: &Arc<Self>, function: ShellFunction) -> Tool {
        let options = &self.options;
        let shell = match options.mode {
            ShellMode::Persistent => &self.session_shell,
            ShellMode::Stateless => &self.stateless_shell,
        };
        let is_windows = options.host.is_windows();
        let description = describe::describe(
            options.mode,
            shell,
            is_windows,
            options.timeout,
            options.limits,
            options.workdir.is_none() || options.keep_directory,
        );
        let executor = Arc::clone(self);
        shell_function(executor, function, description, options.approval)
    }

    /// The session of the persistent mode, as soon as it started.
    #[must_use]
    pub fn session(&self) -> Option<Arc<ShellSession>> {
        self.slot().clone()
    }

    /// The variables that a new shell gets now.
    ///
    /// # Errors
    ///
    /// `PATH` has no full path. A shell would look for programs in the working directory then.
    pub fn variables(&self) -> Result<Variables, ShellError> {
        let host = &*self.options.host;
        let mut variables = if self.options.clean_env {
            Variables::new()
        } else {
            host.variables()
        };
        if let Some(names) = &self.options.inherit {
            let is_same = |one: &str, two: &str| {
                one == two || host.is_windows() && one.eq_ignore_ascii_case(two)
            };
            variables.retain(|name, _| {
                let name = name.to_str();
                name.is_some_and(|name| names.iter().any(|one| is_same(one, name)))
            });
        }
        for (name, value) in &self.options.env {
            if host.is_windows() {
                variables.retain(|other, _| !other.eq_ignore_ascii_case(name));
            }
            let name = OsString::from(name);
            match value {
                Some(value) => variables.insert(name, value.into()),
                None => variables.remove(&name),
            };
        }
        restrict_executable_search(variables, host)
    }

    fn slot(&self) -> MutexGuard<'_, Option<Arc<ShellSession>>> {
        self.session.lock().unwrap_or_else(PoisonError::into_inner)
    }

    async fn started(&self) -> Result<Arc<ShellSession>, ShellError> {
        let _lifecycle = self.lifecycle.lock().await;
        let session = self.session();
        let session = if let Some(session) = session {
            session
        } else {
            let options = SessionOptions {
                workdir: self.workdir.as_ref().map(PathBuf::from),
                directory: self
                    .workdir
                    .clone()
                    .filter(|_| !self.options.keep_directory),
                variables: Some(self.variables()?),
                limits: self.options.limits,
                close_after_timeout: self.options.host.is_windows(),
                ..SessionOptions::default()
            };
            let session = Arc::new(ShellSession::new(self.session_shell.clone(), options)?);
            *self.slot() = Some(Arc::clone(&session));
            session
        };
        session.start().await?;
        Ok(session)
    }

    async fn execute(
        &self,
        command: &str,
        timeout: Option<Duration>,
        execution: &mut Execution,
    ) -> Result<ShellResult, ShellError> {
        if execution.enabled {
            execution.start = self.start_directory();
        }
        if self.options.mode == ShellMode::Stateless {
            execution.workdir.clone_from(&execution.start);
            let options = StatelessOptions {
                workdir: self.workdir.as_ref().map(PathBuf::from),
                variables: Some(self.variables()?),
                timeout,
                limits: self.options.limits,
            };
            return run_stateless(&self.stateless_shell, command, &options).await;
        }
        let session = match self.session() {
            Some(session) => session,
            None => self.started().await?,
        };
        if !execution.enabled {
            return session.run(command, timeout).await;
        }
        let workdir = &mut execution.workdir;
        session
            .run_with_workdir(command, timeout, None, workdir)
            .await
    }

    /// The real directory of a command that has its own shell.
    fn start_directory(&self) -> Option<String> {
        let path = match &self.workdir {
            Some(path) => std::fs::canonicalize(path)
                .ok()
                .filter(|path| path.is_dir()),
            None => std::env::current_dir().ok(),
        };
        path?.into_os_string().into_string().ok()
    }
}

impl ShellExecutor for LocalShellTool {
    fn state_ids(&self) -> Vec<StateId> {
        match self.options.mode {
            ShellMode::Persistent => vec![self.memory.clone()],
            ShellMode::Stateless => Vec::new(),
        }
    }

    fn family(&self) -> ShellFamily {
        let shell = &self.stateless_shell;
        // There are no texts for `cmd`, and the ones of PowerShell fit better than the others.
        if is_powershell(shell) || is_cmd(shell) {
            ShellFamily::PowerShell
        } else {
            ShellFamily::Posix
        }
    }

    fn start(&self) -> BoxFuture<'_, Result<(), ShellError>> {
        Box::pin(async {
            match self.options.mode {
                ShellMode::Persistent => self.started().await.map(drop),
                ShellMode::Stateless => Ok(()),
            }
        })
    }

    fn close(&self) -> BoxFuture<'_, Result<(), ShellError>> {
        Box::pin(async {
            let _lifecycle = self.lifecycle.lock().await;
            let session = self.session();
            if let Some(session) = session {
                session.close().await;
            }
            // It stays until here, so a command that comes during the close belongs to the closed session and gets an error.
            self.slot().take();
            Ok(())
        })
    }

    /// Runs a command after the policy and the audit hook. It does not ask for an approval: that is the work of the agent.
    fn run<'a>(
        &'a self,
        command: &'a str,
        timeout: Option<Duration>,
    ) -> BoxFuture<'a, Result<ShellResult, ShellError>> {
        Box::pin(async move {
            mark_feature_used(features::TOOLS_SHELL);
            let options = &self.options;
            let hook = options.on_command.as_ref();
            admit(
                &options.policy,
                hook,
                command,
                self.workdir.clone(),
                log::policy,
            )?;
            let mut execution = Execution::new();
            let timeout = timeout.or(options.timeout);
            let result = self.execute(command, timeout, &mut execution).await;
            execution.finish(&result);
            result
        })
    }
}

/// A full path, so that it means the same after a `cd`.
fn full_text(path: &std::path::Path) -> Result<String, ShellError> {
    let full = std::path::absolute(path);
    let full = full.map_err(|error| ShellError::Options(format!("workdir is wrong: {error}")))?;
    let text = full.into_os_string().into_string();
    text.map_err(|_| ShellError::Options("workdir must be a text in UTF-8".to_owned()))
}

//! Commands in a container.

mod arguments;
mod container;
mod options;

use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use agent_framework_core::telemetry::{features, mark_feature_used};
use agent_framework_core::{BoxFuture, StateId, Tool};
use tokio::time::timeout;
use uuid::Uuid;

use super::capture::{CaptureOptions, capture_until};
use super::executor::{ShellExecutor, ShellFunction, admit, shell_function};
use super::host::{Host, ThisHost};
use super::resolve::Input;
use super::search::require_full_path;
use super::session::{CountOnDrop, SessionOptions, ShellSession};
use super::stateless::{program, result};
use super::{ShellError, ShellFamily, ShellMode, ShellResult};
use crate::process::{GRACE, Process};
use container::{Container, Removal, client};

pub use arguments::{command_arguments, exec_arguments, run_arguments};
pub use options::DockerShellOptions;

/// Ends everything except the first process. The check is for a container that shares the processes of the computer: there it does nothing
/// and fails, and the container goes away instead.
const END_PROCESSES: &str = "case \"$(tr '\\000' ' ' < /proc/1/cmdline)\" in *'sleep infinity'*) kill -s KILL -- -1; exit 0;; esac; \
                             exit 1";

/// Runs commands in a container of Docker or of a program with the same commands.
///
/// The container is the protection, so a shell without approval is possible. How good it is depends on the options, the image and Docker.
///
/// In the persistent mode one container and one shell in it run all commands, so the tool belongs to one conversation of one person. A
/// command that does not end in its time ends with all its processes, and the container stays. When a run or the tool is dropped, its
/// container goes away in the background. [`ShellExecutor::close`] waits for that.
#[derive(Debug)]
pub struct DockerShellTool {
    options: DockerShellOptions,
    name: String,
    /// One command at a time, together with the cleaning after it.
    turn: tokio::sync::Mutex<()>,
    /// Changes with each close, so a command that waited during a close does not start a new container.
    closes: AtomicU64,
    /// Held during a start, a cleaning and a close.
    lifecycle: tokio::sync::Mutex<()>,
    state: Mutex<State>,
    removal: Removal,
    /// Names what a session keeps between two commands.
    memory: StateId,
}

#[derive(Debug, Default)]
struct State {
    // The order counts for a drop: first the local program, then the container.
    session: Option<Arc<ShellSession>>,
    container: Option<Container>,
}

impl DockerShellTool {
    /// Checks the options. It does not start anything and does not look whether Docker is there, see [`is_docker_available`].
    ///
    /// # Errors
    ///
    /// The path of the program is no full path, or a limit is 0.
    pub fn new(mut options: DockerShellOptions) -> Result<Self, ShellError> {
        options.limits.check()?;
        require_full_path(&options.docker_binary, "docker_binary", &*options.host)?;
        if let Some(folder) = &mut options.host_workdir {
            // Docker takes a short name for the name of a volume.
            let full = std::path::absolute(&*folder);
            *folder = full.map_err(ShellError::io("host_workdir is wrong"))?;
            if folder.to_str().is_none() {
                let text = "host_workdir must be a text in UTF-8";
                return Err(ShellError::Options(text.to_owned()));
            }
        }
        let name = options.container_name.clone();
        Ok(Self {
            name: name.unwrap_or_else(new_name),
            options,
            turn: tokio::sync::Mutex::default(),
            closes: AtomicU64::new(0),
            lifecycle: tokio::sync::Mutex::default(),
            state: Mutex::default(),
            removal: Removal::default(),
            memory: StateId::new(),
        })
    }

    /// The name of the container of the session.
    #[must_use]
    pub fn container_name(&self) -> &str {
        &self.name
    }

    /// The session of the persistent mode, as soon as it started.
    #[must_use]
    pub fn session(&self) -> Option<Arc<ShellSession>> {
        self.state().session.clone()
    }

    /// The tool for an agent.
    pub fn as_function(self: &Arc<Self>, function: ShellFunction) -> Tool {
        let intro = "Execute a single shell command inside an isolated Docker container and return its stdout, stderr, and \
                     exit code.";
        let description = match self.options.mode {
            ShellMode::Persistent => format!(
                "{intro} Commands run in a persistent session so `cd` and environment variables from previous calls are \
                 preserved within the container."
            ),
            ShellMode::Stateless => format!(
                "{intro} Each command runs in a fresh container, so `cd` and environment variables do not persist \
                 between calls."
            ),
        };
        let executor = Arc::clone(self);
        shell_function(executor, function, description, self.options.approval)
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    async fn started(&self) -> Result<Arc<ShellSession>, ShellError> {
        let _lifecycle = self.lifecycle.lock().await;
        let session = self.session();
        let session = if let Some(session) = session {
            session
        } else {
            let options = &self.options;
            let mut container = self.start_container().await?;
            container.is_used();
            let binary = &options.docker_binary;
            let shell = exec_arguments(binary, &self.name, &options.shell, Input::Session);
            let session_options = SessionOptions {
                limits: options.limits,
                close_after_timeout: options.host.is_windows(),
                ..SessionOptions::default()
            };
            let session = Arc::new(ShellSession::new(shell, session_options)?);
            let mut state = self.state();
            state.container = Some(container);
            state.session = Some(Arc::clone(&session));
            session
        };
        session.start().await?;
        Ok(session)
    }

    /// Starts the container that all commands share.
    async fn start_container(&self) -> Result<Container, ShellError> {
        self.removal.end().await;
        let container = Container::new(&self.options, &self.name, &self.removal);
        let arguments = run_arguments(&self.options, &self.name);
        // It goes on when this future is dropped. Only its end says whether there is a container to remove.
        let started = tokio::spawn(container.start(arguments)).await;
        started.unwrap_or_else(|error| {
            let text = format!("Failed to start container: {error}");
            Err(ShellError::DockerNotAvailable(text))
        })
    }

    /// Runs a command and cleans up after it, before the next command gets the container.
    async fn run_in_session(
        &self,
        command: &str,
        timeout: Option<Duration>,
    ) -> Result<ShellResult, ShellError> {
        let closes = self.closes.load(Ordering::Acquire);
        let _turn = self.turn.lock().await;
        if closes != self.closes.load(Ordering::Acquire) {
            let text = "the container was closed while the command waited";
            return Err(ShellError::Session(text.to_owned()));
        }
        let mut guard = DropContainer {
            tool: self,
            is_done: false,
        };
        let result = self.run_and_clean(command, timeout).await;
        guard.is_done = true;
        result
    }

    async fn run_and_clean(
        &self,
        command: &str,
        timeout: Option<Duration>,
    ) -> Result<ShellResult, ShellError> {
        let session = match self.session() {
            Some(session) => session,
            None => self.started().await?,
        };
        let result = session.run(command, timeout).await;
        if session.process_id().await.is_none() {
            // The local program ended, and the command in the container did not notice it.
            self.end_processes().await;
        }
        result
    }

    /// Ends all processes in the container except its first one, so the next shell starts in an empty container with the same files.
    async fn end_processes(&self) {
        let _lifecycle = self.lifecycle.lock().await;
        if self.session().is_none() {
            // Somebody closed the tool.
            return;
        }
        let options = &self.options;
        let (binary, shell) = (&options.docker_binary, &options.shell);
        let mut arguments = exec_arguments(binary, &self.name, shell, Input::Argument);
        arguments.push(END_PROCESSES.to_owned());
        let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
        let ended = client(&arguments, Some(options.cleanup_time)).await;
        if matches!(&ended, Ok(ended) if ended.exit_code == 0 && !ended.timed_out) {
            return;
        }
        tracing::warn!(
            "the processes in container {} did not end; removing it",
            self.name
        );
        self.remove_container().await;
    }

    async fn remove_container(&self) {
        let container = {
            let mut state = self.state();
            state.session.take();
            state.container.take()
        };
        if let Some(mut container) = container {
            container.remove().await;
        }
    }

    /// Runs a command in a container of its own.
    async fn run_alone(
        &self,
        command: &str,
        time: Option<Duration>,
    ) -> Result<ShellResult, ShellError> {
        let name = new_name();
        let arguments = command_arguments(&self.options, &name, command);
        let mut program = program(&arguments, None, None)?;
        program
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let started = Instant::now();
        // Before the process, so that a drop ends the local program first.
        let mut container = Container::new(&self.options, &name, &self.removal);
        let (process, pipes) = match Process::start(program) {
            Ok(started) => started,
            Err(error) => {
                container.forget();
                return Err(ShellError::io("the container program did not start")(error));
            }
        };
        let options = CaptureOptions {
            timeout: time,
            limits: self.options.limits,
            ..CaptureOptions::default()
        };
        let stop = Box::pin(async {
            container.kill().await;
            // It ends by itself when its container is gone, and then it says how.
            let _ = timeout(GRACE, process.wait()).await;
            process.kill(GRACE).await;
        });
        let captured = capture_until(&process, pipes.stdout, pipes.stderr, options, stop);
        let captured = Box::pin(captured).await;
        let captured =
            captured.map_err(ShellError::io("the output of the shell cannot be read"))?;
        container.forget();
        process.release();
        Ok(result(&captured, process.exit_code(), started.elapsed()))
    }
}

impl ShellExecutor for DockerShellTool {
    fn state_ids(&self) -> Vec<StateId> {
        match self.options.mode {
            ShellMode::Persistent => vec![self.memory.clone()],
            ShellMode::Stateless => Vec::new(),
        }
    }

    /// Always a shell of Linux, also on Windows.
    fn family(&self) -> ShellFamily {
        ShellFamily::Posix
    }

    /// Starts the container of a session. It can take long, because Docker loads the image when it is not there.
    fn start(&self) -> BoxFuture<'_, Result<(), ShellError>> {
        Box::pin(async {
            match self.options.mode {
                ShellMode::Persistent => {
                    // A new shell must not start before the cleaning after the old one.
                    let _turn = self.turn.lock().await;
                    self.started().await.map(drop)
                }
                ShellMode::Stateless => Ok(()),
            }
        })
    }

    fn close(&self) -> BoxFuture<'_, Result<(), ShellError>> {
        Box::pin(async {
            self.closes.fetch_add(1, Ordering::AcqRel);
            let _lifecycle = self.lifecycle.lock().await;
            // Commands that came during the close are refused too.
            let _again = CountOnDrop(&self.closes);
            let session = self.session();
            if let Some(session) = session {
                session.close().await;
            }
            self.remove_container().await;
            // A run that was dropped before removes its container too. A start can still load a large image, so this wait has a limit.
            let limit = self.options.cleanup_time.saturating_mul(4);
            if timeout(limit, self.removal.end()).await.is_err() {
                tracing::warn!(
                    "a dropped start of a container still runs; it is removed after its start"
                );
            }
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
            let workdir = Some(options.workdir.clone());
            admit(&options.policy, hook, command, workdir, |_| {})?;
            let timeout = timeout.or(options.timeout);
            match options.mode {
                ShellMode::Persistent => self.run_in_session(command, timeout).await,
                ShellMode::Stateless => Box::pin(self.run_alone(command, timeout)).await,
            }
        })
    }
}

/// A run that is gone leaves a command or a half cleaned container behind, so the container goes away. Only the run whose turn it is has
/// one, so no other command uses the container now.
struct DropContainer<'a> {
    tool: &'a DockerShellTool,
    is_done: bool,
}

impl Drop for DropContainer<'_> {
    fn drop(&mut self) {
        if !self.is_done {
            let ended = std::mem::take(&mut *self.tool.state());
            // After the lock: this starts a program.
            drop(ended);
        }
    }
}

fn new_name() -> String {
    let id = Uuid::new_v4().simple().to_string();
    format!("af-shell-{}", id.get(..12).unwrap_or(&id))
}

/// Whether a program for containers is there and its service answers within 5 seconds. A short or relative path is never there, because the
/// working directory would decide which program runs.
pub async fn is_docker_available(binary: &str) -> bool {
    if require_full_path(binary, "binary", &ThisHost).is_err() || !ThisHost.is_file(binary) {
        return false;
    }
    let arguments = [binary, "version", "--format", "{{.Server.Version}}"];
    let answer = client(&arguments, Some(Duration::from_secs(5))).await;
    matches!(answer, Ok(answer) if answer.exit_code == 0 && !answer.timed_out && !answer.stdout.trim().is_empty())
}

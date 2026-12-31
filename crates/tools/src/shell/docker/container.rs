//! Ends containers. The end of the local program alone does not end its container.

use agent_framework_core::telemetry::{log_private, log_text};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use tokio::time::sleep;

use super::DockerShellOptions;
use crate::shell::buffer::OutputLimits;
use crate::shell::stateless::{program, run_program};
use crate::shell::{ShellError, ShellResult};

const LIMITS: OutputLimits = OutputLimits {
    stdout: 4096,
    stderr: 4096,
};
const POLL: Duration = Duration::from_millis(20);

/// Runs one command of the container program. It gets no input.
pub(super) async fn client(
    arguments: &[&str],
    time: Option<Duration>,
) -> Result<ShellResult, ShellError> {
    let arguments: Vec<String> = arguments.iter().map(|&text| text.to_owned()).collect();
    let mut program = program(&arguments, None, None)?;
    program.stdin(Stdio::null());
    run_program(program, time, LIMITS).await
}

/// A container that this program started. When it is dropped, the container is removed in the background.
#[derive(Debug)]
pub(super) struct Container {
    binary: String,
    name: String,
    /// For the start and for one command of the cleanup.
    time: Duration,
    /// The container is there for sure. Else it can still come when its client is gone.
    is_sure: bool,
    /// No other container can have this name.
    is_own_name: bool,
    removal: Removal,
    /// Another container with this name has to wait.
    busy: Option<Busy>,
    is_gone: bool,
}

impl Container {
    pub(super) fn new(options: &DockerShellOptions, name: &str, removal: &Removal) -> Self {
        Self {
            binary: options.docker_binary.clone(),
            name: name.to_owned(),
            time: options.cleanup_time,
            is_sure: false,
            is_own_name: options.container_name.as_deref() != Some(name),
            removal: removal.clone(),
            busy: None,
            is_gone: false,
        }
    }

    /// Starts it with the arguments of `docker run -d`. There is no time limit: the image can be large.
    pub(super) async fn start(mut self, arguments: Vec<String>) -> Result<Self, ShellError> {
        self.busy = Some(Busy::new(&self.removal));
        let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
        let started = client(&arguments, None).await;
        if !is_ok(&started) {
            // Docker removes what it made. A container with this name can belong to somebody else.
            self.is_gone = true;
        }
        let started = started.map_err(|error| {
            let binary = &self.binary;
            ShellError::DockerNotAvailable(format!("Failed to start {binary}: {error}"))
        })?;
        if started.exit_code != 0 {
            return Err(ShellError::DockerNotAvailable(format!(
                "Failed to start container ({}): {}",
                started.exit_code,
                started.stderr.trim()
            )));
        }
        self.is_sure = true;
        let id: String = started.stdout.trim().chars().take(12).collect();
        tracing::info!("started docker container {} (id={id})", self.name);
        Ok(self)
    }

    /// Somebody uses it now, so nobody has to wait for its end.
    pub(super) fn is_used(&mut self) {
        self.busy = None;
    }

    /// The container is gone without our help.
    pub(super) fn forget(&mut self) {
        self.is_gone = true;
    }

    /// Ends a container that runs one command.
    pub(super) async fn kill(&mut self) {
        let arguments = [&*self.binary, "kill", "--signal", "KILL", &self.name];
        let name = &self.name;
        if is_ok(&client(&arguments, Some(self.time)).await) {
            self.is_gone = true;
            return;
        }
        tracing::warn!("docker kill of {name} did not succeed; attempting docker rm -f");
        let result = self.remove_once(self.time).await;
        if !is_ok(&result) {
            let problem = problem(&result);
            // Safe in a log: `problem` asks the switch for private data.
            tracing::error!("docker rm -f {name} failed ({problem}); container may be leaked");
        }
        self.is_gone = true;
    }

    /// Removes the container of a session.
    pub(super) async fn remove(&mut self) {
        let result = self.remove_once(self.time.saturating_mul(2)).await;
        let name = &self.name;
        if !is_ok(&result) {
            let problem = problem(&result);
            // Safe in a log: `problem` asks the switch for private data.
            tracing::warn!(
                "docker rm -f {name} did not succeed on first attempt ({problem}); retrying"
            );
            let result = self.remove_once(self.time).await;
            if !is_ok(&result) {
                let problem = self::problem(&result);
                // Safe in a log: `problem` asks the switch for private data.
                tracing::error!(
                    "docker rm -f {name} failed after retry ({problem}); container may be running and require manual cleanup"
                );
            }
        }
        self.is_gone = true;
    }

    async fn remove_once(&self, time: Duration) -> Result<ShellResult, ShellError> {
        client(&[&self.binary, "rm", "-f", &self.name], Some(time)).await
    }
}

fn is_ok(result: &Result<ShellResult, ShellError>) -> bool {
    matches!(result, Ok(result) if result.exit_code == 0 && !result.timed_out)
}

/// Why it did not work, for a log line. The text of Docker is there only when the program allows it.
fn problem(result: &Result<ShellResult, ShellError>) -> String {
    match result {
        Ok(result) if result.timed_out => "timed out".to_owned(),
        Ok(result) => {
            let text = log_private(result.stderr.trim());
            format!("rc={}, err={text}", result.exit_code)
        }
        Err(error) => log_text(error).to_string(),
    }
}

impl Drop for Container {
    /// It cannot wait here, and maybe the runtime ends too. So the program starts at once, and a thread looks after it.
    fn drop(&mut self) {
        if self.is_gone {
            return;
        }
        if !self.is_sure && !self.is_own_name {
            let name = &self.name;
            tracing::warn!("the start of container {name} did not end; it may be leaked");
            return;
        }
        let (binary, name, time) = (self.binary.clone(), self.name.clone(), self.time);
        let first = start_removal(&binary, &name);
        let is_sure = self.is_sure;
        let rounds = if is_sure { 1 } else { 2 };
        let busy = self.busy.take();
        let busy = busy.unwrap_or_else(|| Busy::new(&self.removal));
        let work = move || {
            let _busy = busy;
            let mut child = first;
            for round in 1..=rounds {
                // One that did not start yet cannot be removed, and that is good too.
                if !child.is_some_and(|child| ended(child, time)) && is_sure {
                    tracing::error!("docker rm -f {name} failed; container may be leaked");
                }
                if round == rounds {
                    return;
                }
                std::thread::sleep(Duration::from_secs(1));
                child = start_removal(&binary, &name);
            }
        };
        if std::thread::Builder::new().spawn(work).is_err() {
            tracing::error!("no thread for the removal of a container; it may be leaked");
        }
    }
}

fn start_removal(binary: &str, name: &str) -> Option<Child> {
    let mut command = Command::new(binary);
    command.args(["rm", "-f", name]);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // The signal that ends this program must not end the removal.
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    command.spawn().ok()
}

/// Waits for a program and ends it after this time. The answer says whether it ended well.
fn ended(mut child: Child, time: Duration) -> bool {
    // A time that no clock can show never ends.
    let until = Instant::now().checked_add(time);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) if until.is_none_or(|until| Instant::now() < until) => {
                std::thread::sleep(POLL);
            }
            Ok(None) | Err(_) => {
                // It can end in this moment. The wait collects it in both cases.
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

/// Counts the containers that start or end without a caller. Their name is still in use.
#[derive(Debug, Clone, Default)]
pub(super) struct Removal(Arc<AtomicUsize>);

impl Removal {
    /// Waits until a new container can have the name.
    pub(super) async fn end(&self) {
        while self.0.load(Ordering::Acquire) > 0 {
            sleep(POLL).await;
        }
    }
}

#[derive(Debug)]
struct Busy(Removal);

impl Busy {
    fn new(removal: &Removal) -> Self {
        removal.0.fetch_add(1, Ordering::AcqRel);
        Self(removal.clone())
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        self.0.0.fetch_sub(1, Ordering::AcqRel);
    }
}

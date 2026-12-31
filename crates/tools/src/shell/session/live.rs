//! The shell that runs right now.

use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tokio::io::AsyncWriteExt;
use tokio::process::{ChildStdin, Command};
use tokio::sync::Mutex;
use tokio::task::AbortHandle;
use tokio::time::{sleep, timeout};

use super::feed::{Answer, SessionOutput, Stream};
use super::script::Dialect;
use crate::process::{GRACE, Process};
use crate::shell::ShellError;

/// How long the last output of a shell that ended can take.
const LAST_OUTPUT: Duration = Duration::from_millis(500);

/// A running shell with its pipes. To drop it ends everything that it started.
#[derive(Debug)]
pub(super) struct Live {
    pub(super) process: Process,
    pub(super) output: Arc<SessionOutput>,
    pub(super) dialect: Dialect,
    stdin: Mutex<Option<ChildStdin>>,
    readers: Vec<AbortHandle>,
    closed: AtomicBool,
}

impl Live {
    pub(super) fn start(mut command: Command, dialect: Dialect) -> Result<Self, ShellError> {
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let start = Process::start(command);
        let (process, pipes) = start.map_err(ShellError::io("the shell did not start"))?;
        let output = Arc::new(SessionOutput::default());
        let mut readers = Vec::new();
        if let Some(stdout) = pipes.stdout {
            let output = Arc::clone(&output);
            let read = async move { output.read(stdout, Stream::Stdout).await };
            readers.push(tokio::spawn(read).abort_handle());
        }
        if let Some(stderr) = pipes.stderr {
            let output = Arc::clone(&output);
            let read = async move { output.read(stderr, Stream::Stderr).await };
            readers.push(tokio::spawn(read).abort_handle());
        }
        Ok(Self {
            process,
            output,
            dialect,
            stdin: Mutex::new(pipes.stdin),
            readers,
            closed: AtomicBool::new(false),
        })
    }

    /// Whether the shell can take a command.
    pub(super) fn is_running(&self) -> bool {
        !self.closed.load(Ordering::Acquire) && self.process.exit_code().is_none()
    }

    pub(super) async fn write(&self, text: &str) -> Result<(), ShellError> {
        let mut stdin = self.stdin.lock().await;
        let written = match &mut *stdin {
            Some(stdin) => stdin.write_all(text.as_bytes()).await.is_ok(),
            None => false,
        };
        if written {
            return Ok(());
        }
        let text = "persistent shell session is no longer alive";
        Err(ShellError::Session(text.to_owned()))
    }

    /// Waits for the end of the running command, or of the shell.
    pub(super) async fn answer(&self, limit: u64) -> Result<Answer, ShellError> {
        let ended = async {
            self.process.wait().await;
            sleep(LAST_OUTPUT).await;
        };
        tokio::select! {
            biased;
            answer = self.output.answer(limit) => return answer,
            () = ended => {}
        }
        // A job in the background can still hold the outputs open, and nobody would ever write the end of the command.
        self.output.stop();
        self.output.answer(limit).await
    }

    /// Asks the shell to end, and then ends everything that is left of it.
    pub(super) async fn close(&self) {
        self.closed.store(true, Ordering::Release);
        // Without this, a dropped future would leave a shell that nobody can use.
        let guard = KillOnDrop(self);
        if self.process.exit_code().is_none() {
            let exit = async {
                // A shell that is already gone does not read it.
                let _ = self.write("exit\n").await;
                self.stdin.lock().await.take();
                self.process.wait().await;
            };
            // After this time it is ended without its help.
            let _ = timeout(GRACE, exit).await;
        }
        self.process.kill(GRACE).await;
        drop(guard);
        self.stop_reading();
    }

    /// Ends everything at once and does not wait.
    pub(super) fn close_now(&self) {
        self.closed.store(true, Ordering::Release);
        self.process.kill_now();
        self.stop_reading();
    }

    fn stop_reading(&self) {
        for reader in &self.readers {
            reader.abort();
        }
        self.output.stop();
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        // The process ends its tree itself.
        self.stop_reading();
    }
}

struct KillOnDrop<'a>(&'a Live);

impl Drop for KillOnDrop<'_> {
    fn drop(&mut self) {
        if self.0.process.is_owned() {
            self.0.close_now();
        }
    }
}

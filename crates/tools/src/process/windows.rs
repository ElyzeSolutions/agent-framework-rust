//! Ends a tree of processes on Windows.

use std::future::Future;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::Notify;
use tokio::time::timeout;

use super::Process;

/// `CREATE_NEW_PROCESS_GROUP`.
pub(super) const NEW_GROUP: u32 = 0x0000_0200;

/// The first process. Windows knows the ones below it, and its program `taskkill` ends them.
#[derive(Debug)]
pub(super) struct Tree {
    first: u32,
    end: Arc<Notify>,
}

impl Tree {
    pub(super) fn new(first: u32) -> Self {
        Self {
            first,
            end: Arc::default(),
        }
    }

    pub(super) fn id(&self) -> u32 {
        self.first
    }

    /// Ready when the waiter must end the first process itself.
    pub(super) fn end_of_first(&self) -> impl Future<Output = ()> + Send + 'static {
        let end = Arc::clone(&self.end);
        async move { end.notified().await }
    }

    /// `Ctrl+Break` needs a call that is not safe in Rust.
    #[expect(clippy::unused_self, reason = "the other systems need it")]
    pub(super) fn interrupt(&self) {}

    pub(super) async fn kill(&self, process: &Process, grace: Duration) {
        if process.exit_code().is_some() {
            return;
        }
        if let Some(command) = self.taskkill() {
            let mut command = tokio::process::Command::from(command);
            command.kill_on_drop(true);
            if let Ok(mut killer) = command.spawn() {
                // Without an answer in time the first process is ended below.
                let _ = timeout(grace, killer.wait()).await;
            }
        }
        self.end.notify_one();
        // Without an answer there is nothing more to do.
        let _ = timeout(grace, process.wait()).await;
    }

    pub(super) fn kill_now(&self, first_lives: bool) {
        if !first_lives {
            return;
        }
        if let Some(mut command) = self.taskkill() {
            // It needs the first process to find the others, so this waits. It fails when the process is gone.
            let _ = command.status();
        }
        self.end.notify_one();
    }

    fn taskkill(&self) -> Option<Command> {
        let path = PathBuf::from(super::taskkill::path(
            std::env::var("SystemRoot").ok().as_deref(),
            |path| std::path::Path::new(path).is_file(),
        )?);
        let mut command = Command::new(path);
        command
            .args(["/T", "/F", "/PID", &self.first.to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        Some(command)
    }
}

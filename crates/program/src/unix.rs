//! A program and its group.

use std::io;
use std::process::ExitStatus;

use rustix::process::{Pid, Signal, kill_process_group};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

/// The first program of a group. A drop ends the whole group by force.
pub(crate) struct Tree {
    child: Child,
    group: Option<Pid>,
}

impl Tree {
    pub(crate) fn start(
        mut command: Command,
    ) -> io::Result<(Self, Option<ChildStdin>, Option<ChildStdout>)> {
        // `Ctrl+C` in a terminal reaches this program only, and it then ends the other one. A signal also reaches what belongs to it.
        command.process_group(0);
        let mut child = command.spawn()?;
        let (input, output) = (child.stdin.take(), child.stdout.take());
        let id = child.id().and_then(|id| i32::try_from(id).ok());
        let group = id.and_then(Pid::from_raw);
        Ok((Self { child, group }, input, output))
    }

    /// Waits for the first program.
    pub(crate) async fn wait(&mut self) -> io::Result<ExitStatus> {
        self.child.wait().await
    }

    pub(crate) fn terminate(&self) {
        self.signal(Signal::TERM);
    }

    pub(crate) fn kill(&mut self) {
        self.signal(Signal::KILL);
        // It ended already when this fails.
        let _ = self.child.start_kill();
    }

    fn signal(&self, signal: Signal) {
        if let Some(group) = self.group {
            // It fails when nobody is left. The system gives the number of a group to nobody else while the group has a member.
            let _ = kill_process_group(group, signal);
        }
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        self.kill();
    }
}

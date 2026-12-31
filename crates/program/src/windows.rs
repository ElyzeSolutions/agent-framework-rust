//! A program and its job. All programs that it starts are in the job too.

use std::io;
use std::process::ExitStatus;

use process_wrap::tokio::{ChildWrapper, CommandWrap, JobObject, KillOnDrop};
use tokio::process::{ChildStdin, ChildStdout, Command};

/// The first program of a job. A drop ends the whole job by force.
pub(crate) struct Tree(Box<dyn ChildWrapper>);

impl Tree {
    pub(crate) fn start(
        command: Command,
    ) -> io::Result<(Self, Option<ChildStdin>, Option<ChildStdout>)> {
        let mut command = CommandWrap::from(command);
        // The system also ends the job when this process ends.
        let mut child = command.wrap(KillOnDrop).wrap(JobObject).spawn()?;
        let (input, output) = (child.stdin().take(), child.stdout().take());
        Ok((Self(child), input, output))
    }

    /// Waits for the first program. The others can still run.
    pub(crate) async fn wait(&mut self) -> io::Result<ExitStatus> {
        self.0.inner_mut().wait().await
    }

    /// Windows has no signal that asks a program to end.
    pub(crate) fn terminate(&mut self) {
        self.kill();
    }

    pub(crate) fn kill(&mut self) {
        // They ended already when this fails.
        let _ = self.0.start_kill();
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        self.kill();
    }
}

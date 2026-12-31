//! A program that ends together with everything that it started.
//!
//! A shell command can start other programs: a build, a server, a watcher. To end only the first program would leave the others behind.
//! A [`Process`] is the first program of a tree. [`Process::kill`] ends the tree in order, and a drop ends it at once.

#[cfg(unix)]
mod table;
pub mod taskkill;
#[cfg(unix)]
#[path = "unix.rs"]
mod tree;
#[cfg(not(unix))]
#[path = "windows.rs"]
mod tree;

use std::io;
use std::process::ExitStatus;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tokio::process::{ChildStderr, ChildStdin, ChildStdout, Command};
use tokio::sync::watch;

use tree::Tree;

/// How long a program can take to end in order before it is ended by force.
pub const GRACE: Duration = Duration::from_secs(2);

/// The ends of the pipes to a new program. An end is `None` when the command does not ask for a pipe.
#[derive(Debug)]
#[non_exhaustive]
pub struct Pipes {
    /// Writes to the input of the program.
    pub stdin: Option<ChildStdin>,
    /// Reads the normal output of the program.
    pub stdout: Option<ChildStdout>,
    /// Reads the error output of the program.
    pub stderr: Option<ChildStderr>,
}

/// A running program and everything that it starts.
///
/// To drop it ends the whole tree at once, also in the middle of [`Self::kill`]. Call [`Self::release`] when the work ended well and
/// the programs in the background can go on.
#[derive(Debug)]
#[must_use = "the program ends when this value is dropped"]
pub struct Process {
    tree: Tree,
    exit: watch::Receiver<Option<i32>>,
    owned: AtomicBool,
}

impl Process {
    /// Starts a program as the first one of its own group. It must run inside a Tokio runtime.
    ///
    /// # Errors
    ///
    /// The program cannot start, for example because there is no such file or no such working directory.
    pub fn start(mut command: Command) -> io::Result<(Self, Pipes)> {
        // A reader could steal input from the terminal, so the group is not the one of the terminal.
        #[cfg(unix)]
        command.process_group(0);
        #[cfg(windows)]
        command.creation_flags(tree::NEW_GROUP);
        // Without its waiter, for example when the runtime ends, the program ends too.
        command.kill_on_drop(true);
        let mut child = command.spawn()?;
        let pid = child
            .id()
            .ok_or_else(|| io::Error::other("the new program has no id"))?;
        let pipes = Pipes {
            stdin: child.stdin.take(),
            stdout: child.stdout.take(),
            stderr: child.stderr.take(),
        };
        let tree = Tree::new(pid);
        let end = tree.end_of_first();
        let (send, exit) = watch::channel(None);
        tokio::spawn(async move {
            let status = tokio::select! {
                status = child.wait() => status,
                () = end => {
                    // It can be gone already. Then the wait below says so.
                    let _ = child.start_kill();
                    child.wait().await
                }
            };
            send.send_replace(Some(status.map_or(-1, exit_code)));
        });
        let process = Self {
            tree,
            exit,
            owned: AtomicBool::new(true),
        };
        Ok((process, pipes))
    }

    /// The id of the program.
    #[must_use]
    pub fn id(&self) -> u32 {
        self.tree.id()
    }

    /// The exit code, when the program ended. A signal that ended it is the negative number of the signal.
    #[must_use]
    pub fn exit_code(&self) -> Option<i32> {
        *self.exit.borrow()
    }

    /// Waits for the end of the program and gives its exit code. Programs in the background can still run.
    pub async fn wait(&self) -> i32 {
        let mut exit = self.exit.clone();
        // The sender only goes away without a value when the runtime ends.
        let code = exit.wait_for(Option::is_some).await;
        code.ok().and_then(|code| *code).unwrap_or(-1)
    }

    /// Asks the program to stop its current work, as `Ctrl+C` does. Windows has no safe way to do that, so nothing happens there.
    pub fn interrupt(&self) {
        if self.exit_code().is_none() {
            self.tree.interrupt();
        }
    }

    /// Ends the program and everything that it started: first in order, and after `grace` by force.
    ///
    /// It also ends programs of the group that outlive the first one. A program that left the group is found as long as its parents live.
    pub async fn kill(&self, grace: Duration) {
        self.tree.kill(self, grace).await;
        self.release();
    }

    /// Ends everything at once and does not wait.
    pub fn kill_now(&self) {
        self.tree.kill_now(self.exit_code().is_none());
        self.release();
    }

    /// Whether a drop still ends the programs.
    #[must_use]
    pub fn is_owned(&self) -> bool {
        self.owned.load(Ordering::Acquire)
    }

    /// Gives up the control: a drop does not end the programs any more.
    pub fn release(&self) {
        self.owned.store(false, Ordering::Release);
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        if self.is_owned() {
            self.kill_now();
        }
    }
}

/// The exit code of a program as Python gives it.
fn exit_code(status: ExitStatus) -> i32 {
    #[cfg(unix)]
    if let Some(signal) = std::os::unix::process::ExitStatusExt::signal(&status) {
        return -signal;
    }
    status.code().unwrap_or(-1)
}

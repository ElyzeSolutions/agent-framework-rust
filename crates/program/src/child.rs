//! A real child process. It never outlives this value for longer than the time that it gets to end in order.

use std::io;
use std::process::Stdio;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{Error, ErrorKind, Result};
use tokio::process::{Child, Command};
use tokio::runtime::Handle;
use tokio::time::timeout;

use crate::{GRACE, Launcher, Program, ProgramCommand, RunningProgram};

/// Starts real programs.
#[derive(Debug, Clone, Copy, Default)]
pub struct ChildLauncher;

impl Launcher for ChildLauncher {
    fn launch(&self, command: ProgramCommand) -> BoxFuture<'_, Result<Program>> {
        Box::pin(std::future::ready(start(&command)))
    }
}

fn start(command: &ProgramCommand) -> Result<Program> {
    if let Some(folder) = &command.folder
        && !folder.is_dir()
    {
        let text = format!("Working directory does not exist: {}", folder.display());
        return Err(Error::new(ErrorKind::Agent, text));
    }
    let failed = |error: io::Error| {
        let text = format!("'{}' did not start: {error}", command.program.display());
        Error::new(ErrorKind::Agent, text).with_source(error)
    };
    let mut process = Command::new(&command.program);
    process
        .args(&command.arguments)
        .env_clear()
        .envs(&command.environment)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        // The messages for a person go where the ones of this program go. Nobody keeps them.
        .stderr(Stdio::inherit())
        .kill_on_drop(true);
    // `Ctrl+C` in a terminal reaches this program only, and it then ends the other one. A signal also reaches what belongs to it.
    #[cfg(unix)]
    process.process_group(0);
    if let Some(folder) = &command.folder {
        process.current_dir(folder);
    }
    let mut child = process.spawn().map_err(failed)?;
    let (Some(input), Some(output)) = (child.stdin.take(), child.stdout.take()) else {
        return Err(failed(io::Error::other("it has no pipes")));
    };
    Ok(Program {
        output: Box::new(output),
        input: Box::new(input),
        running: Box::new(ChildProgram(Some(Tree::new(child)))),
    })
}

/// The program until its end was seen.
struct ChildProgram(Option<Tree>);

impl RunningProgram for ChildProgram {
    fn wait(&mut self) -> BoxFuture<'_, Option<i32>> {
        Box::pin(async {
            let tree = self.0.as_mut()?;
            let status = tree.child.wait().await;
            // The drop ends what the program left behind.
            self.0 = None;
            status.ok()?.code()
        })
    }

    fn terminate(&mut self) {
        if let Some(tree) = &mut self.0 {
            tree.terminate();
        }
    }

    fn kill(&mut self) {
        if let Some(tree) = &mut self.0 {
            tree.kill();
        }
    }
}

impl Drop for ChildProgram {
    /// Nobody can wait here. So a task gives the program its time: it can have commands in groups of their own, and only it can end
    /// them.
    fn drop(&mut self) {
        let Some(mut tree) = self.0.take() else {
            return;
        };
        tree.terminate();
        if let Ok(runtime) = Handle::try_current() {
            runtime.spawn(async move {
                // The drop of the tree ends it by force, also when the runtime ends this task.
                let _ = timeout(GRACE, tree.child.wait()).await;
            });
        }
    }
}

/// The program and its group.
struct Tree {
    child: Child,
    #[cfg(unix)]
    group: Option<rustix::process::Pid>,
}

impl Tree {
    fn new(child: Child) -> Self {
        Self {
            #[cfg(unix)]
            group: child
                .id()
                .and_then(|id| i32::try_from(id).ok())
                .and_then(rustix::process::Pid::from_raw),
            child,
        }
    }

    #[cfg(unix)]
    fn signal(&self, signal: rustix::process::Signal) {
        if let Some(group) = self.group {
            // It fails when nobody is left. The system gives the number of a group to nobody else while the group has a member.
            let _ = rustix::process::kill_process_group(group, signal);
        }
    }

    fn terminate(&mut self) {
        #[cfg(unix)]
        self.signal(rustix::process::Signal::TERM);
        // There is no such signal here.
        #[cfg(not(unix))]
        self.kill();
    }

    fn kill(&mut self) {
        #[cfg(unix)]
        self.signal(rustix::process::Signal::KILL);
        // It ended already when this fails.
        let _ = self.child.start_kill();
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        self.kill();
    }
}

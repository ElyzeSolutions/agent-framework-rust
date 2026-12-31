//! A real child process. It never outlives this value for longer than the time that it gets to end in order.

use std::io;
use std::process::Stdio;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{Error, ErrorKind, Result};
use tokio::process::Command;
use tokio::runtime::Handle;
use tokio::time::timeout;

use crate::tree::Tree;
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
    if let Some(folder) = &command.folder {
        process.current_dir(folder);
    }
    let (tree, input, output) = Tree::start(process).map_err(failed)?;
    let (Some(input), Some(output)) = (input, output) else {
        return Err(failed(io::Error::other("it has no pipes")));
    };
    Ok(Program {
        output: Box::new(output),
        input: Box::new(input),
        running: Box::new(ChildProgram(Some(tree))),
    })
}

/// The program until its end was seen.
struct ChildProgram(Option<Tree>);

impl RunningProgram for ChildProgram {
    fn wait(&mut self) -> BoxFuture<'_, Option<i32>> {
        Box::pin(async {
            let tree = self.0.as_mut()?;
            let status = tree.wait().await;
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
                let _ = timeout(GRACE, tree.wait()).await;
            });
        }
    }
}

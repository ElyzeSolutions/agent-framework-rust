//! Child processes for the agents that run in another program.
//!
//! [`ChildLauncher`] starts a program without a shell. It gets only the variables of [`ProgramCommand::environment`]. It runs in a
//! group of its own, and a drop of [`Program::running`] ends the whole group: first in order, and after [`GRACE`] by force. Windows has no
//! signal for an end in order, so there the group ends by force at once. A test can put its own [`Launcher`] in its place.

mod child;
mod find;
#[cfg(unix)]
#[path = "unix.rs"]
mod tree;
#[cfg(windows)]
#[path = "windows.rs"]
mod tree;
mod variables;

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fmt;
use std::path::PathBuf;
use std::time::Duration;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::Result;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::time::timeout;

pub use child::ChildLauncher;
pub use find::find;
pub use variables::variables;

/// How long the program can take to end in order, before the next stronger way.
pub const GRACE: Duration = Duration::from_secs(5);

/// How to start a program. No shell reads it. `Debug` shows no value.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ProgramCommand {
    /// The file of the program.
    pub program: PathBuf,
    /// The arguments.
    pub arguments: Vec<String>,
    /// All variables of the environment.
    pub environment: BTreeMap<String, OsString>,
    /// The folder where it works.
    pub folder: Option<PathBuf>,
}

impl ProgramCommand {
    /// A program without arguments, without variables, in the folder of this process.
    pub fn new(program: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
            arguments: Vec::new(),
            environment: BTreeMap::new(),
            folder: None,
        }
    }
}

impl fmt::Debug for ProgramCommand {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let flags = self.arguments.iter().filter(|text| text.starts_with("--"));
        let flags = flags.map(|flag| flag.split('=').next().unwrap_or_default());
        f.debug_struct("ProgramCommand")
            .field("program", &self.program)
            .field("flags", &flags.collect::<Vec<_>>())
            .field("environment", &self.environment.keys().collect::<Vec<_>>())
            .field("folder", &self.folder)
            .finish()
    }
}

/// Starts programs. The default starts a real one. A test can put its own in its place.
pub trait Launcher: Send + Sync {
    /// Starts the program.
    fn launch(&self, command: ProgramCommand) -> BoxFuture<'_, Result<Program>>;
}

/// A program that runs.
#[non_exhaustive]
pub struct Program {
    /// What the program writes.
    pub output: Box<dyn AsyncRead + Send + Unpin>,
    /// What the program reads.
    pub input: Box<dyn AsyncWrite + Send + Unpin>,
    /// Its end. A drop must end the program too.
    pub running: Box<dyn RunningProgram>,
}

impl Program {
    /// A program with its two streams.
    #[must_use]
    pub fn new(
        output: Box<dyn AsyncRead + Send + Unpin>,
        input: Box<dyn AsyncWrite + Send + Unpin>,
        running: Box<dyn RunningProgram>,
    ) -> Self {
        Self {
            output,
            input,
            running,
        }
    }
}

/// The way to end a program.
pub trait RunningProgram: Send {
    /// Waits for the end. The answer is the exit code when there is one.
    fn wait(&mut self) -> BoxFuture<'_, Option<i32>>;

    /// Asks the program to end.
    fn terminate(&mut self);

    /// Ends the program by force.
    fn kill(&mut self);
}

/// Ends a program that does not end by itself: first in order, then by force.
pub async fn end(running: &mut dyn RunningProgram) {
    running.terminate();
    if timeout(GRACE, running.wait()).await.is_err() {
        running.kill();
        // It cannot refuse this, but the system can be slow.
        let _ = timeout(GRACE, running.wait()).await;
    }
}

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;

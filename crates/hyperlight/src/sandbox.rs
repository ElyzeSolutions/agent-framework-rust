//! The border to the virtual machines.

use std::path::PathBuf;
use std::sync::Arc;

use super::host::HostTools;
use super::{AllowedDomain, SandboxLimits};

/// Starts virtual machines of Hyperlight.
///
/// A runtime that cannot start one gives [`SandboxError::Unavailable`]. It must never run the code in another way.
pub trait SandboxRuntime: Send + Sync {
    /// What runs inside.
    fn guest(&self) -> Guest {
        Guest::default()
    }

    /// Starts a sandbox. This blocks the thread. All later calls for this sandbox, and its drop, come from the same thread.
    ///
    /// # Errors
    ///
    /// The sandbox did not start.
    fn start(&self, setup: SandboxSetup) -> Result<Box<dyn Sandbox>, SandboxError>;
}

/// The program inside of the sandbox that runs the code. It is only a description.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Guest {
    /// The kind of the sandbox.
    pub backend: String,
    /// The name of the program.
    pub module: Option<String>,
    /// The file of the program.
    pub module_path: Option<PathBuf>,
    /// Code that does nothing. It runs once before the first real code, so that the program inside is ready.
    pub warm_up: String,
}

impl Default for Guest {
    /// Python in WebAssembly.
    fn default() -> Self {
        Self {
            backend: "wasm".to_owned(),
            module: Some("python_guest.path".to_owned()),
            module_path: None,
            warm_up: "None".to_owned(),
        }
    }
}

/// What a new sandbox gets. The code must reach nothing else.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct SandboxSetup {
    /// The names for `call_tool`.
    pub tools: Vec<String>,
    /// Calls these tools.
    pub host: HostTools,
    /// The folder that the code can read as `/input`. The sandbox must refuse to write there.
    pub input: Option<PathBuf>,
    /// The folder that the code can write as `/output`.
    pub output: Option<PathBuf>,
    /// The only places in the network. When the list is empty, there is no network.
    pub domains: Vec<AllowedDomain>,
    /// The limits that the sandbox must keep itself.
    pub limits: SandboxLimits,
}

/// One virtual machine. It stays on the thread that started it.
pub trait Sandbox {
    /// A handle that can end a run from another thread.
    fn interrupt(&self) -> Arc<dyn Interrupt>;

    /// Runs code to its end. All files of the code are complete when this returns.
    ///
    /// # Errors
    ///
    /// The run was ended by [`Interrupt::kill`], or the sandbox failed. An exception in the code is no error here.
    fn run(&mut self, code: &str) -> Result<RunResult, SandboxError>;

    /// Remembers the state of now.
    ///
    /// # Errors
    ///
    /// The sandbox failed.
    fn save(&mut self) -> Result<(), SandboxError>;

    /// Goes back to the state of [`Sandbox::save`], so that nothing of an earlier run is left. It must also work after an interrupt.
    ///
    /// # Errors
    ///
    /// The sandbox failed. Nobody uses it again then.
    fn restore(&mut self) -> Result<(), SandboxError>;

    /// Whether files can appear a moment after the end of a run. Then each run without a file waits for up to a second, and the sandbox is
    /// not used again.
    fn has_late_files(&self) -> bool {
        false
    }
}

/// Ends a run.
pub trait Interrupt: Send + Sync {
    /// Ends the code that runs now. The answer is `false` when that is not possible at this moment, for example during a call of a tool. Then
    /// the question comes again. Without a run it does nothing, and it must not end a later one.
    fn kill(&self) -> bool;
}

/// What the code gave.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunResult {
    /// Whether the code came to its end without an exception.
    pub is_success: bool,
    /// What it printed.
    pub stdout: String,
    /// What it printed as an error, with the text of an exception.
    pub stderr: String,
}

/// Why a sandbox did not do its work.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum SandboxError {
    /// This computer cannot run the sandbox.
    #[error("{0}")]
    Unavailable(String),
    /// [`Interrupt::kill`] ended the run.
    #[error("the run was interrupted")]
    Interrupted,
    /// The sandbox needs whole addresses for the network and not only names. It starts again with `http` and `https` for each name.
    #[error("{0}")]
    NeedsAddresses(String),
    /// Something else.
    #[error("{0}")]
    Failed(String),
}

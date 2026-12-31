//! Commands in a shell.

mod buffer;
pub(crate) mod capture;
mod docker;
mod environment;
mod error;
mod executor;
pub(crate) mod host;
mod local;
mod policy;
mod quote;
mod resolve;
mod result;
mod search;
mod session;
mod stateless;

pub use buffer::OutputLimits;
pub use docker::{DockerShellOptions, DockerShellTool, is_docker_available};
pub use environment::{
    ShellEnvironment, ShellEnvironmentOptions, ShellEnvironmentProvider, ShellFamily,
    default_instructions,
};
pub use error::ShellError;
pub use executor::{CommandHook, ShellApproval, ShellExecutor, ShellFunction, shell_function};
pub use local::{LocalShellOptions, LocalShellTool, ShellMode};
pub use policy::{Pattern, ShellDecision, ShellPolicy, ShellRequest};
pub use resolve::ShellCommand;
pub use result::ShellResult;
pub use session::{SessionOptions, ShellSession};

/// The inside, for the tests and the other crates of this repository. They have no promise: each release can change or remove them.
#[doc(hidden)]
pub mod parts {
    pub use super::buffer::{OutputBuffer, TextBuffer, truncate_head_tail};
    pub use super::capture::{CaptureOptions, Captured, capture};
    pub use super::docker::{command_arguments, exec_arguments, run_arguments};
    pub use super::host::{Host, ThisHost, Variables};
    pub use super::quote::{quote_posix, quote_powershell};
    pub use super::resolve::{Input, add_command_flag, is_powershell, resolve_shell};
    pub use super::search::{find_executable, require_full_path, restrict_executable_search};
    pub use super::session::{
        CommandOutput, Dialect, SessionOutput, Stream, command_script, parse_status,
    };
    pub use super::stateless::{StatelessOptions, run_stateless};
}

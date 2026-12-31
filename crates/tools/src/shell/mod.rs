//! Commands in a shell.

mod buffer;
mod capture;
mod error;
mod host;
mod policy;
mod quote;
mod resolve;
mod result;
mod search;
mod stateless;

pub use buffer::OutputLimits;
pub use error::ShellError;
pub use policy::{Pattern, ShellDecision, ShellPolicy, ShellRequest};
pub use resolve::ShellCommand;
pub use result::ShellResult;

/// The parts of the shells, for a program that makes its own one.
pub mod parts {
    pub use super::buffer::{OutputBuffer, TextBuffer, truncate_head_tail};
    pub use super::capture::{CaptureOptions, Captured, capture};
    pub use super::host::{Host, ThisHost, Variables};
    pub use super::quote::{quote_posix, quote_powershell};
    pub use super::resolve::{Input, add_command_flag, is_powershell, resolve_shell};
    pub use super::search::{find_executable, require_full_path, restrict_executable_search};
    pub use super::stateless::{StatelessOptions, run_stateless};
}

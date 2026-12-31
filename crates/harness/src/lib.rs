//! Parts that give an agent more to work with. Each one works without the others, and [`HarnessBuilder`] makes an agent with all of
//! them.
//!
//! - [`mod@agent`]: the agent with all parts.
//! - [`approval`]: approvals that count for several calls, and approvals without a person.
//! - [`background`]: other agents that work while the agent goes on.
//! - [`file_access`]: reads, writes and searches files that sessions can share. A person approves each call, unless the program says
//!   otherwise.
//! - [`file_memory`]: notes that the model writes for itself, one folder for each session.
//! - [`files`]: the places for these files, for example a folder that no path can leave.
//! - [`looping`]: runs the agent again until its work is done.
//! - [`mod@todo`]: a list of tasks that the model keeps itself.
//! - [`mode`]: ways to work, for example `plan` and `execute`.

pub mod agent;
pub mod approval;
pub mod background;
pub mod file_access;
pub mod file_memory;
pub mod files;
pub mod looping;
pub mod mode;
mod rounds;
mod state;
mod texts;
pub mod todo;
mod tools;
mod work;

pub use agent::HarnessBuilder;
pub use approval::ToolApproval;
pub use background::BackgroundAgentsProvider;
pub use file_access::FileAccessProvider;
pub use file_memory::FileMemoryProvider;
pub use looping::AgentLoop;
pub use mode::ModeProvider;
pub use todo::TodoProvider;

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;

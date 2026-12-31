//! Python code of a model in the interpreter Monty.
//!
//! With one tool, `execute_code`, the model can do the work of many calls: it writes a program that calls the other tools, and only the
//! result comes back. [`MontyCodeActProvider`] adds the tool to an agent, and [`execute_code`] makes the tool alone.
//!
//! Monty is an interpreter for a part of Python. Its code reaches nothing of this computer: each call of a tool, each file and each question to
//! the system comes to this program, and this crate answers it. Files exist only below a [`FileMount`]. There are limits for time, memory,
//! output and calls of tools.
//!
//! The interpreter itself is behind the trait [`MontyRuntime`]. It must run in a process of its own, because an error in it must not end this
//! program. There is no way to run the code without it: a provider needs a runtime, and a runtime that does not start is an error.
//!
//! The feature `pool` brings the runtime `PoolRuntime`. It starts the program `monty`, which `cargo install monty-runtime` puts on a computer.

mod bridge;
mod capture;
mod error;
mod function;
mod gate;
mod limits;
mod mounts;
mod options;
mod output;
#[cfg(feature = "pool")]
mod pool;
mod provider;
mod runtime;
mod stubs;
mod texts;

pub use error::MontyError;
pub use function::execute_code;
pub use limits::ResourceLimits;
pub use mounts::{FileMount, MountMode, WORKSPACE_PATH};
pub use options::MontyOptions;
#[cfg(feature = "pool")]
pub use pool::PoolRuntime;
pub use provider::MontyCodeActProvider;
pub use runtime::{Answer, CallAnswer, MontyRuntime, MontySession, Program, Started, Step};

pub use agent_framework_tools::code_act::CodeActApproval;
pub use agent_framework_tools::sandbox::HostFailure;

/// The inside, for the tests and the other crates of this repository. They have no promise: each release can change or remove them.
#[doc(hidden)]
pub mod parts {
    pub use super::bridge::{Outcome, run};
    pub use super::capture::{CaptureLimits, MountStates};
    pub use super::function::contents;
    pub use super::gate::{Turn, Turns};
    pub use super::output::Output;
    pub use super::stubs::type_stubs;
    pub use super::texts::{describe, instructions};
    pub use agent_framework_tools::sandbox::WalkLimits;
}

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;

//! Code of a model in small virtual machines of Hyperlight.
//!
//! With one tool, `execute_code`, the model can do the work of many calls: it writes a program that calls the other tools, and only the
//! result comes back. [`HyperlightCodeActProvider`] adds the tool to an agent, and [`execute_code`] makes the tool alone.
//!
//! The code runs in a virtual machine of its own. It can read a copy of some files below `/input`, write files below `/output`, call the tools
//! of the program, and reach the hosts in a list. Nothing else is there. There are limits for time, memory, files, printed text and calls of
//! tools. After a run the machine goes back to its first state, so no run sees anything of another one.
//!
//! The virtual machine itself is behind the trait [`SandboxRuntime`]. There is no way to run the code without it: a provider needs a runtime,
//! and a runtime that does not start is an error. [`Sandboxes`] keeps some machines ready.
//!
//! The feature `wasm` brings the runtime `WasmRuntime`, which runs Python in WebAssembly in a real virtual machine. The program gives it the
//! file of the guest.

mod control;
mod domains;
mod error;
mod folders;
mod function;
mod host;
mod input;
mod limits;
mod mounts;
mod options;
mod output;
mod pool;
mod provider;
mod sandbox;
mod texts;
#[cfg(feature = "wasm")]
mod wasm;
mod worker;

pub use domains::AllowedDomain;
pub use error::HyperlightError;
pub use function::execute_code;
pub use host::HostTools;
pub use limits::{HyperlightLimits, SandboxLimits};
pub use mounts::{FileMount, INPUT_PATH, OUTPUT_PATH};
pub use options::HyperlightOptions;
pub use pool::Sandboxes;
pub use provider::HyperlightCodeActProvider;
pub use sandbox::{
    Guest, Interrupt, RunResult, Sandbox, SandboxError, SandboxRuntime, SandboxSetup,
};
#[cfg(feature = "wasm")]
pub use wasm::WasmRuntime;

pub use agent_framework_tools::code_act::CodeActApproval;
pub use agent_framework_tools::sandbox::HostFailure;

/// The inside, for the tests and the other crates of this repository. They have no promise: each release can change or remove them.
#[doc(hidden)]
pub mod parts {
    pub use super::folders::Folders;
    pub use super::function::contents;
    pub use super::input::Input;
    pub use super::mounts::normalize_mount_path;
    pub use super::output::collect;
    pub use super::texts::{describe, files, instructions};
    pub use super::worker::Report;
}

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;

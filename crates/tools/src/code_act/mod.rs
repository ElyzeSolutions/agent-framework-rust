//! Python code that the model writes and this computer runs.
//!
//! With one tool, `execute_code`, the model can do the work of many calls: it writes a program that calls the other tools, and only the
//! result comes back. [`CodeActProvider`] adds the tool to an agent, and [`code_function`] makes the tool alone.
//!
//! **This is no sandbox.** The code runs in its own Python process, without the variables of this one, with limits, and after a check of what
//! it uses. All that finds mistakes. It does not hold somebody who wants to get out. So the program must run where the code can do no harm:
//! in a container, in a virtual machine, or as a hosted agent. A person approves each run, unless the program chooses
//! [`CodeActApproval::FromTools`].

mod bridge;
mod error;
mod function;
mod message;
mod mounts;
mod options;
mod provider;
mod python;
mod python_json;
mod texts;
mod validator;

pub use error::CodeActError;
pub use function::{EXECUTE_CODE, code_function};
pub(crate) use mounts::media_type;
pub use mounts::{FileMount, MountMode};
pub use options::{CodeActApproval, CodeActLimits, CodeActOptions, ValidationOptions};
pub use provider::CodeActProvider;
use validator::CodeValidator;

/// The inside, for the tests and the other crates of this repository. They have no promise: each release can change or remove them.
#[doc(hidden)]
pub mod parts {
    pub use super::function::{contents, needs_approval};
    pub use super::message::CodeResult;
    pub use super::mounts::{MountSnapshot, normalize_mount_path};
    pub use super::python::{check_python, code_variables};
    pub use super::texts::{INSTRUCTIONS, describe};
    pub use super::validator::CodeValidator;
}

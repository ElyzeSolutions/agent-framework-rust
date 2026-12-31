//! What each provider needs that runs code of a model in a real sandbox and lets it call tools of the program.
//!
//! The sandbox itself is in the crate of the provider. Here are only the parts around it: the tools that the code can call, the text about
//! them, the calls with their limit, and the files that come out of a folder without a way around it.

mod calls;
mod files;
mod texts;
mod tool_set;

pub(crate) use calls::host_failure;
pub use calls::{HostCalls, HostFailure};
pub use files::{FileRead, FoundFile, Walk, WalkLimits, WalkProblem, is_link, read_found, walk};
pub use texts::{ListStyle, tool_lines};
pub use tool_set::ToolSet;

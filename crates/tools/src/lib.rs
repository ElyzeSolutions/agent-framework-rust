//! Tools that run something on the computer of the agent.
//!
//! - [`shell`]: commands in a local shell or in a container, with a policy, limits and an approval.
//! - [`process`]: a program that ends together with everything that it started. The shells use it.
//!
//! These tools can do whatever the program itself can do. So a person approves each call, unless the program says otherwise.

pub mod process;
pub mod shell;

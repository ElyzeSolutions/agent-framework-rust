//! Tools that run something on the computer of the agent.
//!
//! - [`shell`]: commands in a local shell or in a container, with a policy, limits and an approval.
//! - [`code_act`]: Python code of the model that can call the other tools.
//! - [`sandbox`]: the parts around a real sandbox, for the crates that have one.
//! - [`process`]: a program that ends together with everything that it started. The others use it.
//!
//! These tools can do whatever the program itself can do. So a person approves each call, unless the program says otherwise.
//!
//! The local shell gets all variables of the program by default, also keys and passwords. See
//! [`LocalShellOptions::inherit`](shell::LocalShellOptions::inherit) to name the ones that it gets.

pub mod code_act;
pub mod process;
pub mod sandbox;
pub mod shell;

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;

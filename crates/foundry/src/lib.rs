//! Microsoft Foundry for Agent Framework for Rust.
//!
//! - [`project`]: the connection to a Foundry project. All clients of this crate use it.
//! - [`chat`]: the models of a project.
//! - [`tools`]: the tools that Foundry runs.

pub mod chat;
mod consent;
mod features;
pub mod project;
pub mod tools;

pub use chat::{FoundryChatClient, FoundryChatClientBuilder};
pub use project::FoundryProject;

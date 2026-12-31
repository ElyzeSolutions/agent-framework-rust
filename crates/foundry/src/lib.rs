//! Microsoft Foundry for Agent Framework for Rust.
//!
//! - [`project`]: the connection to a Foundry project. All clients of this crate use it.
//! - [`chat`]: the models of a project.
//! - [`agent`]: the agents that live in a project.
//! - [`tools`]: the tools that Foundry runs.

pub mod agent;
pub mod chat;
mod consent;
mod features;
pub mod project;
pub mod tools;

pub use agent::{FoundryAgent, FoundryAgentClient, FoundryAgentClientBuilder};
pub use chat::{FoundryChatClient, FoundryChatClientBuilder};
pub use project::FoundryProject;

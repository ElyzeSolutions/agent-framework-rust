//! Microsoft Foundry for Agent Framework for Rust.
//!
//! - [`project`]: the connection to a Foundry project. All clients of this crate use it.
//! - [`chat`]: the models of a project.
//! - [`agent`]: the agents that live in a project.
//! - [`definition`]: what a project knows about an agent, and how a program publishes one.
//! - [`embeddings`]: texts become vectors, with a model of a project or of a Foundry resource.
//! - [`evals`]: the evaluators of a project.
//! - [`files`]: files and vector stores for the tools of a project.
//! - [`memory`]: what a project remembers about a person.
//! - [`tools`]: the tools that Foundry runs.
//! - `toolbox`: tools and skills of a project behind one MCP address, with the feature `toolbox`, which is on by default.

pub mod agent;
pub mod chat;
mod consent;
pub mod definition;
pub mod embeddings;
pub mod evals;
pub mod files;
pub mod memory;
pub mod project;
#[cfg(feature = "toolbox")]
pub mod toolbox;
pub mod tools;

pub use agent::{FoundryAgent, FoundryAgentClient, FoundryAgentClientBuilder};
pub use chat::{FoundryChatClient, FoundryChatClientBuilder};
pub use definition::{FoundryAgentDefinition, to_prompt_agent};
pub use embeddings::{FoundryEmbeddingClient, FoundryEmbeddingClientBuilder};
pub use evals::{FoundryEvals, FoundryEvalsBuilder};
pub use memory::{FoundryMemory, FoundryMemoryBuilder};
pub use project::FoundryProject;
#[cfg(feature = "toolbox")]
pub use toolbox::{FoundryToolbox, FoundryToolboxBuilder};

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;

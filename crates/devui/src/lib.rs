//! A screen for developers: run your agents and workflows on your own computer and see each event.
//!
//! It is a tool for one developer, not a server for users. It listens only on the own computer, and another address needs a token.

pub mod access;
mod browser;
#[cfg(feature = "cli")]
pub mod cli;
pub mod conversation;
pub mod deploy;
pub mod entity;
pub mod gather;
pub mod input;
mod json;
mod listen;
pub mod map;
mod proxy;
mod refusal;
pub mod run;
mod server;
pub mod trace;
mod way;

#[cfg(feature = "declarative")]
pub use entity::{DefinitionLoader, Factories, Needs};
pub use entity::{Entity, EntityInfo, EntityKind, EntityLoader};
pub use gather::{Backend, Dashboard, Gather, GatherServer, KnownEntity};
pub use proxy::OpenAiProxy;
pub use refusal::{Answer, Refusal};
pub use server::{DevUi, Mode, Server};

// Crates of others, for their types in this interface. The README names the versions.
pub use axum;

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;

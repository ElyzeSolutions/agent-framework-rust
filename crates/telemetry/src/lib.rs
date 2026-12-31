//! Telemetry of Agent Framework for Rust, with the names of the conventions of `OpenTelemetry` for generative AI.
//!
//! - [`ObservedClient`] tells about each request to a model. The tool loop puts it around its client by itself.
//! - [`ObservedEmbeddingClient`] does the same for embeddings.
//! - [`RunSpan`] tells about a run of an agent.
//! - [`LoggedClient`] and [`LoggedAgent`] write log lines, for a program that has no place for spans.
//!
//! Spans go to `tracing`. Measurements and messages go to a [`TelemetrySink`](agent_framework_core::telemetry::TelemetrySink). The
//! switches are in [`Telemetry`](agent_framework_core::telemetry::Telemetry): without a change, no private data is told.

mod agent;
mod chat;
mod content;
mod embeddings;
mod events;
mod logged;
mod operation;
mod record;
mod settings;
mod tools;
mod usage;

pub use agent::{AGENT_PROVIDER, RunFacts, RunSpan};
pub use chat::ObservedClient;
pub use embeddings::{LoggedEmbeddingClient, ObservedEmbeddingClient};
pub use logged::{LoggedAgent, LoggedClient};
pub use record::TelemetryConversation;

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;

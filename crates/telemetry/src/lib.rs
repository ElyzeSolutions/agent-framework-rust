//! Telemetry of Agent Framework for Rust, with the names of the conventions of `OpenTelemetry` for generative AI.
//!
//! - [`ObservedClient`] tells about each request to a model. The tool loop puts it around its client by itself.
//! - [`RunSpan`] tells about a run of an agent.
//!
//! Spans go to `tracing`. Measurements and messages go to a [`TelemetrySink`](agent_framework_core::telemetry::TelemetrySink). The
//! switches are in [`Telemetry`](agent_framework_core::telemetry::Telemetry): without a change, no private data is told.

mod agent;
mod chat;
mod content;
mod events;
mod operation;
mod record;
mod tools;
mod usage;

pub use agent::{AGENT_PROVIDER, RunFacts, RunSpan};
pub use chat::ObservedClient;
pub use record::TelemetryConversation;

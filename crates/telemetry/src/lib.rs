//! Telemetry of Agent Framework for Rust, with the names of the conventions of `OpenTelemetry` for generative AI.
//!
//! - [`ObservedClient`] tells about each request to a model.
//!
//! Spans go to `tracing`. Measurements and messages go to a [`TelemetrySink`](agent_framework_core::telemetry::TelemetrySink). The
//! switches are in [`Telemetry`](agent_framework_core::telemetry::Telemetry): without a change, no private data is told.

mod chat;
mod content;
mod events;
mod operation;
mod record;
mod tools;
mod usage;

pub use chat::ObservedClient;
pub use record::TelemetryConversation;

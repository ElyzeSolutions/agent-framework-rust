//! Brings the telemetry of Agent Framework for Rust to `OpenTelemetry`.
//!
//! - [`layer`] makes spans of `OpenTelemetry` from the spans of `tracing`.
//! - [`OpenTelemetrySink`] takes the measurements and the messages, which `tracing` cannot carry.
//!
//! This crate knows only the interface of `OpenTelemetry`. The program chooses the SDK and the exporters. For a set-up that reads the
//! usual variables, use the crate `agent-framework-rust-exporters`.
//!
//! ```no_run
//! # fn example(
//! #     traces: opentelemetry::global::GlobalTracerProvider,
//! #     metrics: std::sync::Arc<dyn opentelemetry::metrics::MeterProvider + Send + Sync>,
//! # ) {
//! use std::sync::Arc;
//!
//! use agent_framework_core::telemetry::Telemetry;
//! use agent_framework_opentelemetry::OpenTelemetrySink;
//! use tracing_subscriber::layer::SubscriberExt as _;
//!
//! let _subscriber = tracing_subscriber::registry().with(agent_framework_opentelemetry::layer(&traces));
//! let sink = OpenTelemetrySink::new().with_metrics(&*metrics);
//! Telemetry::process().set_sink(Arc::new(sink));
//! # }
//! ```

mod body;
mod filter;
mod layer;
mod sink;

use opentelemetry::InstrumentationScope;

pub use filter::is_framework_line;
pub use layer::layer;
pub use sink::OpenTelemetrySink;

/// The name and the version that all spans, measurements and messages of the framework have as their source.
#[must_use]
pub fn scope() -> InstrumentationScope {
    scope_of("agent_framework")
}

fn scope_of(name: &'static str) -> InstrumentationScope {
    InstrumentationScope::builder(name)
        .with_version(env!("CARGO_PKG_VERSION"))
        .build()
}

// Crates of others, for their types in this interface. The README names the versions.
pub use opentelemetry;
pub use tracing_subscriber;

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;

//! Sets up `OpenTelemetry` for Agent Framework for Rust, with the variables that all programs with `OpenTelemetry` know.
//!
//! ```no_run
//! # async fn example() -> agent_framework_core::types::Result<()> {
//! use agent_framework_core::telemetry::Telemetry;
//! use agent_framework_exporters::Setup;
//! use tracing_subscriber::layer::SubscriberExt as _;
//! use tracing_subscriber::util::SubscriberInitExt as _;
//!
//! // Reads OTEL_EXPORTER_OTLP_ENDPOINT and the other variables.
//! let exporters = Setup::new().service_name("travel-desk").start(Telemetry::process())?;
//! tracing_subscriber::registry().with(exporters.layer()).init();
//!
//! // The program works.
//!
//! exporters.shutdown().await?;
//! # Ok(())
//! # }
//! ```
//!
//! A program that has its own set-up of `OpenTelemetry` does not need this crate, only `agent-framework-rust-opentelemetry`.

mod otlp;
mod pairs;
mod plan;
mod resource;
mod running;
mod setup;
mod views;

pub use otlp::{Compression, Protocol, Signal, Target, Tls};
pub use plan::Plan;
pub use running::Exporters;
pub use setup::Setup;
pub use views::only_framework;

// Crates of others, for their types in this interface. The README names the versions.
pub use opentelemetry;
pub use opentelemetry_sdk;
pub use tracing_subscriber;

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;

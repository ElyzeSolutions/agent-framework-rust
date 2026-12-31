//! What a set-up will do.

use std::time::Duration;

use http::HeaderMap;
use opentelemetry_sdk::Resource;
use opentelemetry_sdk::metrics::Temporality;

use crate::otlp::{Compression, Protocol, Signal, Target, Tls};

/// What [`Setup::start`](crate::Setup::start) makes from the values of the program and the variables. A program can look at it first.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Plan {
    /// Where telemetry goes with the protocol of `OpenTelemetry`. The ones for the extension of VS Code come last.
    pub targets: Vec<Target>,
    /// All telemetry is also written to the standard output.
    pub console: bool,
    /// Who sends the telemetry.
    pub resource: Resource,
}

/// The extension of VS Code listens on this computer. It gets no headers, because they are for another service.
pub(crate) fn vs_code(port: u16) -> impl Iterator<Item = Target> {
    Signal::ALL.into_iter().map(move |signal| Target {
        signal,
        protocol: Protocol::Grpc,
        endpoint: format!("http://localhost:{port}"),
        headers: HeaderMap::new(),
        timeout: Duration::from_secs(10),
        compression: Compression::None,
        tls: Tls::default(),
        temporality: Temporality::default(),
    })
}

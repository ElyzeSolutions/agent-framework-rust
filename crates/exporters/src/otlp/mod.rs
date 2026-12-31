//! Where telemetry goes with the protocol of `OpenTelemetry`.

mod exporters;
mod grpc;
mod http;
mod options;
mod tls;

use std::fmt;
use std::time::Duration;

use ::http::HeaderMap;
use agent_framework_core::SettingValue;
use agent_framework_core::telemetry::Origin;
use opentelemetry_sdk::metrics::Temporality;

pub(crate) use exporters::{log_exporter, metric_exporter, span_exporter};
pub(crate) use options::Options;
pub(crate) use tls::Identity;
pub use tls::Tls;

/// One of the three kinds of telemetry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Signal {
    /// Spans.
    Traces,
    /// Measurements.
    Metrics,
    /// Log lines and messages.
    Logs,
}

impl Signal {
    pub(crate) const ALL: [Self; 3] = [Self::Traces, Self::Metrics, Self::Logs];

    /// The word in the names of the variables.
    const fn variable(self) -> &'static str {
        match self {
            Self::Traces => "TRACES",
            Self::Metrics => "METRICS",
            Self::Logs => "LOGS",
        }
    }

    /// The path that HTTP adds to the common address.
    const fn path(self) -> &'static str {
        match self {
            Self::Traces => "/v1/traces",
            Self::Metrics => "/v1/metrics",
            Self::Logs => "/v1/logs",
        }
    }
}

/// How telemetry is sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum Protocol {
    /// gRPC. This is the default.
    #[default]
    Grpc,
    /// HTTP with binary bodies.
    Http,
}

/// `grpc`, `http/protobuf` or `http`.
impl SettingValue for Protocol {
    fn read(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "grpc" => Some(Self::Grpc),
            "http/protobuf" | "http" => Some(Self::Http),
            _ => None,
        }
    }
}

/// How the bodies are made smaller.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum Compression {
    /// They are sent as they are. This is the default.
    #[default]
    None,
    /// With gzip.
    Gzip,
    /// With deflate, in the form that HTTP has: a zlib stream.
    Deflate,
}

/// `gzip`, `deflate` or `none`.
impl SettingValue for Compression {
    fn read(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "none" => Some(Self::None),
            "gzip" => Some(Self::Gzip),
            "deflate" => Some(Self::Deflate),
            _ => None,
        }
    }
}

/// Where one kind of telemetry goes. A debug text has only the scheme, the host and the port of the address, because the rest can hold a key.
#[derive(Clone)]
#[non_exhaustive]
pub struct Target {
    /// What goes there.
    pub signal: Signal,
    /// How it is sent.
    pub protocol: Protocol,
    /// The complete address.
    pub endpoint: String,
    /// All headers of the program and of the variables. The values are marked as private, so a debug text does not show them.
    pub headers: HeaderMap,
    /// The longest time for one request.
    pub timeout: Duration,
    /// How the bodies are made smaller.
    pub compression: Compression,
    /// The certificates. Only a connection with `https` uses them.
    pub tls: Tls,
    /// If measurements are the sum since the start or since the last request. It has a meaning only for [`Signal::Metrics`].
    pub temporality: Temporality,
}

impl fmt::Debug for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let place = Origin::of(&self.endpoint).map(|origin| origin.url);
        f.debug_struct("Target")
            .field("signal", &self.signal)
            .field("protocol", &self.protocol)
            .field("endpoint", &place.unwrap_or_default())
            .field("headers", &self.headers)
            .field("timeout", &self.timeout)
            .field("compression", &self.compression)
            .field("tls", &self.tls)
            .field("temporality", &self.temporality)
            .finish()
    }
}

impl Target {
    fn is_encrypted(&self) -> bool {
        is_encrypted(&self.endpoint)
    }
}

fn is_encrypted(endpoint: &str) -> bool {
    let start = endpoint.get(..8);
    start.is_some_and(|start| start.eq_ignore_ascii_case("https://"))
}

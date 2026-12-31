//! Makes the exporters of the library for a target.

use agent_framework_core::types::{Error, ErrorKind, Result};
use opentelemetry_otlp::{ExporterBuildError, LogExporter, MetricExporter, SpanExporter};
use tokio::runtime::Handle;

use super::{Protocol, Target, grpc, http};

pub(crate) fn span_exporter(target: &Target) -> Result<SpanExporter> {
    let builder = SpanExporter::builder();
    let runtime = runtime(target)?;
    match target.protocol {
        Protocol::Grpc => grpc::configure(builder.with_tonic(), target).build(),
        Protocol::Http => http::configure(builder.with_http(), target, &runtime)?.build(),
    }
    .map_err(not_built)
}

pub(crate) fn metric_exporter(target: &Target) -> Result<MetricExporter> {
    let builder = MetricExporter::builder();
    let runtime = runtime(target)?;
    match target.protocol {
        Protocol::Grpc => grpc::configure(builder.with_tonic(), target).build(),
        Protocol::Http => http::configure(builder.with_http(), target, &runtime)?.build(),
    }
    .map_err(not_built)
}

pub(crate) fn log_exporter(target: &Target) -> Result<LogExporter> {
    let builder = LogExporter::builder();
    let runtime = runtime(target)?;
    match target.protocol {
        Protocol::Grpc => grpc::configure(builder.with_tonic(), target).build(),
        Protocol::Http => http::configure(builder.with_http(), target, &runtime)?.build(),
    }
    .map_err(not_built)
}

/// The requests need a runtime. gRPC would panic without one.
fn runtime(target: &Target) -> Result<Handle> {
    if target.protocol == Protocol::Grpc && !grpc::is_allowed(&target.headers) {
        let text = "gRPC sets the headers `te` and `content-type` itself.";
        return Err(Error::new(ErrorKind::InvalidValue, text));
    }
    Handle::try_current().map_err(|error| {
        let text = "Start the exporters inside a runtime of tokio.";
        Error::new(ErrorKind::Integration, text).with_source(error)
    })
}

/// The text of the library can hold the address, and an address can hold a key.
#[expect(
    clippy::needless_pass_by_value,
    reason = "the shape of a function for `map_err`"
)]
fn not_built(error: ExporterBuildError) -> Error {
    let text = match error {
        ExporterBuildError::InvalidConfiguration(_) => {
            "The settings of an exporter for the telemetry are not valid."
        }
        ExporterBuildError::InternalFailure(_) => "An exporter for the telemetry did not start.",
    };
    Error::new(ErrorKind::InvalidValue, text)
}

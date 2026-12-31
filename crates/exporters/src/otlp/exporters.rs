//! Makes the exporter for a target.

use agent_framework_core::types::{Error, ErrorKind, Result};
use opentelemetry_otlp::{ExporterBuildError, LogExporter, MetricExporter, SpanExporter};
use opentelemetry_sdk::logs::LoggerProviderBuilder;
use opentelemetry_sdk::metrics::MeterProviderBuilder;
use opentelemetry_sdk::trace::TracerProviderBuilder;
use tokio::runtime::Handle;

use super::{Protocol, Target, grpc, http};
use crate::setup::{Step, periodic};

pub(crate) fn span_exporter(target: &Target) -> Result<Step<TracerProviderBuilder>> {
    let runtime = runtime()?;
    Ok(match target.protocol {
        Protocol::Grpc => {
            let exporter = grpc::Spans::new(target, &runtime)?;
            Box::new(|builder| builder.with_batch_exporter(exporter))
        }
        Protocol::Http => {
            let builder = SpanExporter::builder().with_http();
            let builder = http::configure(builder, target, &runtime)?;
            let exporter = builder.build().map_err(not_built)?;
            Box::new(|builder| builder.with_batch_exporter(exporter))
        }
    })
}

pub(crate) fn metric_exporter(target: &Target) -> Result<Step<MeterProviderBuilder>> {
    let runtime = runtime()?;
    Ok(match target.protocol {
        Protocol::Grpc => periodic(grpc::Metrics::new(target, &runtime)?),
        Protocol::Http => {
            let builder = MetricExporter::builder().with_http();
            let builder = builder.with_temporality(target.temporality);
            let builder = http::configure(builder, target, &runtime)?;
            periodic(builder.build().map_err(not_built)?)
        }
    })
}

pub(crate) fn log_exporter(target: &Target) -> Result<Step<LoggerProviderBuilder>> {
    let runtime = runtime()?;
    Ok(match target.protocol {
        Protocol::Grpc => {
            let exporter = grpc::Logs::new(target, &runtime)?;
            Box::new(|builder| builder.with_batch_exporter(exporter))
        }
        Protocol::Http => {
            let builder = LogExporter::builder().with_http();
            let builder = http::configure(builder, target, &runtime)?;
            let exporter = builder.build().map_err(not_built)?;
            Box::new(|builder| builder.with_batch_exporter(exporter))
        }
    })
}

/// The requests need a runtime.
fn runtime() -> Result<Handle> {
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

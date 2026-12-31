//! Exporters at work.

use std::sync::Arc;

use agent_framework_core::telemetry::Telemetry;
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_opentelemetry::{OpenTelemetrySink, is_framework_line, layer};
use opentelemetry_appender_tracing::layer::OpenTelemetryTracingBridge;
use opentelemetry_sdk::error::OTelSdkResult;
use opentelemetry_sdk::logs::SdkLoggerProvider;
use opentelemetry_sdk::metrics::SdkMeterProvider;
use opentelemetry_sdk::trace::SdkTracerProvider;
use tracing::Subscriber;
use tracing::level_filters::LevelFilter;
use tracing_subscriber::Layer;
use tracing_subscriber::filter::filter_fn;
use tracing_subscriber::registry::LookupSpan;

use crate::otlp::{Signal, log_exporter, metric_exporter, span_exporter};
use crate::setup::periodic;
use crate::{Plan, Setup};

/// The providers that [`Setup::start`] made. A kind of telemetry without an exporter has no provider.
///
/// A clone is the same providers. Call [`shutdown`](Self::shutdown) before the program ends, or the last telemetry is lost.
#[derive(Debug, Clone, Default)]
pub struct Exporters {
    traces: Option<SdkTracerProvider>,
    metrics: Option<SdkMeterProvider>,
    logs: Option<SdkLoggerProvider>,
}

impl Exporters {
    pub(crate) fn start(setup: Setup, plan: Plan, telemetry: &Telemetry) -> Result<Self> {
        let Setup {
            mut spans,
            mut metrics,
            views,
            mut logs,
            ..
        } = setup;
        for target in &plan.targets {
            match target.signal {
                Signal::Traces => {
                    let exporter = span_exporter(target)?;
                    spans.push(Box::new(|builder| builder.with_batch_exporter(exporter)));
                }
                Signal::Metrics => metrics.push(periodic(metric_exporter(target)?)),
                Signal::Logs => {
                    let exporter = log_exporter(target)?;
                    logs.push(Box::new(|builder| builder.with_batch_exporter(exporter)));
                }
            }
        }
        if plan.console {
            let exporter = opentelemetry_stdout::SpanExporter::default();
            spans.push(Box::new(|builder| builder.with_batch_exporter(exporter)));
            let exporter = opentelemetry_stdout::MetricExporter::default();
            metrics.push(periodic(exporter));
            let exporter = opentelemetry_stdout::LogExporter::default();
            logs.push(Box::new(|builder| builder.with_batch_exporter(exporter)));
        }
        let resource = plan.resource;
        let traces = (!spans.is_empty()).then(|| {
            let builder = SdkTracerProvider::builder().with_resource(resource.clone());
            let builder = spans
                .into_iter()
                .fold(builder, |builder, step| step(builder));
            builder.build()
        });
        let metrics = (!metrics.is_empty()).then(|| {
            let builder = SdkMeterProvider::builder().with_resource(resource.clone());
            let steps = views.into_iter().chain(metrics);
            steps.fold(builder, |builder, step| step(builder)).build()
        });
        let logs = (!logs.is_empty()).then(|| {
            let builder = SdkLoggerProvider::builder().with_resource(resource);
            let builder = logs
                .into_iter()
                .fold(builder, |builder, step| step(builder));
            builder.build()
        });
        let exporters = Self {
            traces,
            metrics,
            logs,
        };
        exporters.attach(telemetry);
        Ok(exporters)
    }

    fn attach(&self, telemetry: &Telemetry) {
        if self.is_empty() {
            return;
        }
        let mut sink = OpenTelemetrySink::new();
        if let Some(metrics) = &self.metrics {
            sink = sink.with_metrics(metrics);
        }
        if let Some(logs) = &self.logs {
            sink = sink.with_logs(logs);
        }
        telemetry.set_sink(Arc::new(sink));
    }

    /// Nothing goes out: there was no address and no exporter, or the program disabled the telemetry.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.traces.is_none() && self.metrics.is_none() && self.logs.is_none()
    }

    /// The layer for the subscriber of the program: spans of the program and of the framework, and the log lines of the framework from the
    /// level "info" up.
    #[must_use]
    pub fn layer<S>(&self) -> impl Layer<S> + Send + Sync + use<S>
    where
        S: Subscriber + for<'span> LookupSpan<'span> + Send + Sync,
    {
        let lines = self.logs.as_ref().map(|logs| {
            let lines = filter_fn(is_framework_line).with_max_level_hint(LevelFilter::INFO);
            OpenTelemetryTracingBridge::new(logs)
                .with_filter(lines)
                .boxed()
        });
        let spans = self.traces.as_ref().map(|traces| layer(traces).boxed());
        // The spans come first, because a line gets the ids of the active span.
        let layers: Vec<Box<dyn Layer<S> + Send + Sync>> = spans.into_iter().chain(lines).collect();
        layers
    }

    /// Makes the providers for spans and measurements the ones of the process, so other libraries use them too.
    pub fn set_global(&self) {
        if let Some(traces) = &self.traces {
            opentelemetry::global::set_tracer_provider(traces.clone());
        }
        if let Some(metrics) = &self.metrics {
            opentelemetry::global::set_meter_provider(metrics.clone());
        }
    }

    /// The provider for spans, for example for an own tracer.
    #[must_use]
    pub const fn traces(&self) -> Option<&SdkTracerProvider> {
        self.traces.as_ref()
    }

    /// The provider for measurements, for example for an own counter.
    #[must_use]
    pub const fn metrics(&self) -> Option<&SdkMeterProvider> {
        self.metrics.as_ref()
    }

    /// The provider for log lines and messages.
    #[must_use]
    pub const fn logs(&self) -> Option<&SdkLoggerProvider> {
        self.logs.as_ref()
    }

    /// Sends everything that waits.
    ///
    /// # Errors
    ///
    /// A service did not take the telemetry.
    pub async fn flush(&self) -> Result<()> {
        self.each(
            SdkTracerProvider::force_flush,
            SdkMeterProvider::force_flush,
            SdkLoggerProvider::force_flush,
        )
        .await
    }

    /// Sends everything that waits and stops.
    ///
    /// # Errors
    ///
    /// A service did not take the telemetry, or somebody stopped the exporters before.
    pub async fn shutdown(&self) -> Result<()> {
        // The end alone does not tell that the last spans and lines were lost.
        self.each(
            |traces| {
                let sent = traces.force_flush();
                traces.shutdown().and(sent)
            },
            SdkMeterProvider::shutdown,
            |logs| {
                let sent = logs.force_flush();
                logs.shutdown().and(sent)
            },
        )
        .await
    }

    /// Does something with each provider. The calls wait for requests that run on this runtime, so they have threads of their own.
    async fn each(
        &self,
        traces: fn(&SdkTracerProvider) -> OTelSdkResult,
        metrics: fn(&SdkMeterProvider) -> OTelSdkResult,
        logs: fn(&SdkLoggerProvider) -> OTelSdkResult,
    ) -> Result<()> {
        let mut works = Vec::new();
        if let Some(provider) = self.traces.clone() {
            works.push(tokio::task::spawn_blocking(move || traces(&provider)));
        }
        if let Some(provider) = self.metrics.clone() {
            works.push(tokio::task::spawn_blocking(move || metrics(&provider)));
        }
        if let Some(provider) = self.logs.clone() {
            works.push(tokio::task::spawn_blocking(move || logs(&provider)));
        }
        let mut result = Ok(());
        for work in works {
            // One service that fails must not stop the others.
            let failed = match work.await {
                Ok(Ok(())) => continue,
                Ok(Err(error)) => Error::other(error),
                Err(error) => Error::other(error),
            };
            let text = "Some telemetry did not reach its service.";
            result = Err(Error::new(ErrorKind::Integration, text).with_source(failed));
        }
        result
    }
}

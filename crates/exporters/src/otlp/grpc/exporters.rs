//! One exporter for each kind of telemetry.

use std::time::Duration;

use agent_framework_core::types::Result;
use opentelemetry_proto::tonic::collector::logs::v1::ExportLogsServiceRequest;
use opentelemetry_proto::tonic::collector::logs::v1::logs_service_client::LogsServiceClient;
use opentelemetry_proto::tonic::collector::metrics::v1::ExportMetricsServiceRequest;
use opentelemetry_proto::tonic::collector::metrics::v1::metrics_service_client::MetricsServiceClient;
use opentelemetry_proto::tonic::collector::trace::v1::ExportTraceServiceRequest;
use opentelemetry_proto::tonic::collector::trace::v1::trace_service_client::TraceServiceClient;
use opentelemetry_proto::transform::common::tonic::ResourceAttributesWithSchema;
use opentelemetry_proto::transform::logs::tonic::group_logs_by_resource_and_scope;
use opentelemetry_proto::transform::trace::tonic::group_spans_by_resource_and_scope;
use opentelemetry_sdk::Resource;
use opentelemetry_sdk::error::OTelSdkResult;
use opentelemetry_sdk::logs::{LogBatch, LogExporter};
use opentelemetry_sdk::metrics::Temporality;
use opentelemetry_sdk::metrics::data::ResourceMetrics;
use opentelemetry_sdk::metrics::exporter::PushMetricExporter;
use opentelemetry_sdk::trace::{SpanData, SpanExporter};
use tokio::runtime::Handle;

use super::Connection;
use crate::otlp::Target;

/// Sends a body with the client of a service.
macro_rules! send {
    ($connection:expr, $client:ident, $body:expr) => {{
        let body = $body;
        let once = move |connection: Connection| {
            let request = connection.request(body.clone());
            let mut client = $client::new(connection.channel);
            if let Some(form) = connection.compression {
                client = client.send_compressed(form).accept_compressed(form);
            }
            async move { client.export(request).await }
        };
        $connection.send(once).await
    }};
}

/// Sends spans.
#[derive(Debug)]
pub(crate) struct Spans {
    connection: Connection,
    resource: ResourceAttributesWithSchema,
}

/// Sends measurements.
#[derive(Debug)]
pub(crate) struct Metrics {
    connection: Connection,
    temporality: Temporality,
}

/// Sends log lines and messages.
#[derive(Debug)]
pub(crate) struct Logs {
    connection: Connection,
    resource: ResourceAttributesWithSchema,
}

impl Spans {
    pub(crate) fn new(target: &Target, runtime: &Handle) -> Result<Self> {
        Ok(Self {
            connection: Connection::new(target, runtime)?,
            resource: ResourceAttributesWithSchema::default(),
        })
    }
}

impl Metrics {
    pub(crate) fn new(target: &Target, runtime: &Handle) -> Result<Self> {
        Ok(Self {
            connection: Connection::new(target, runtime)?,
            temporality: target.temporality,
        })
    }
}

impl Logs {
    pub(crate) fn new(target: &Target, runtime: &Handle) -> Result<Self> {
        Ok(Self {
            connection: Connection::new(target, runtime)?,
            resource: ResourceAttributesWithSchema::default(),
        })
    }
}

impl SpanExporter for Spans {
    async fn export(&self, batch: Vec<SpanData>) -> OTelSdkResult {
        let resource_spans = group_spans_by_resource_and_scope(batch, &self.resource);
        let body = ExportTraceServiceRequest { resource_spans };
        send!(self.connection, TraceServiceClient, body)
    }

    fn set_resource(&mut self, resource: &Resource) {
        self.resource = resource.into();
    }
}

impl PushMetricExporter for Metrics {
    async fn export(&self, metrics: &ResourceMetrics) -> OTelSdkResult {
        let body = ExportMetricsServiceRequest::from(metrics);
        send!(self.connection, MetricsServiceClient, body)
    }

    fn force_flush(&self) -> OTelSdkResult {
        Ok(())
    }

    fn shutdown_with_timeout(&self, _: Duration) -> OTelSdkResult {
        Ok(())
    }

    fn temporality(&self) -> Temporality {
        self.temporality
    }
}

impl LogExporter for Logs {
    async fn export(&self, batch: LogBatch<'_>) -> OTelSdkResult {
        let resource_logs = group_logs_by_resource_and_scope(&batch, &self.resource);
        let body = ExportLogsServiceRequest { resource_logs };
        send!(self.connection, LogsServiceClient, body)
    }

    fn set_resource(&mut self, resource: &Resource) {
        self.resource = resource.into();
    }
}

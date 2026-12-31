//! Layers around an embedding client.

use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_core::embedding::{
    EmbeddingClient, EmbeddingClientInfo, EmbeddingOptions, Embeddings,
};
use agent_framework_core::telemetry::{Telemetry, names};
use agent_framework_core::types::{Content, JsonMap, Result, UsageDetails};
use serde_json::Value;
use tracing::Instrument as _;

use crate::logged::{Watch, parts};
use crate::operation::{Operation, Start};

/// An embedding client that tells about each request: a span `embeddings {model}`, the time and the tokens.
///
/// The inputs and the vectors are never told. With [`Telemetry::is_sensitive`] the span has the more options of the request and the
/// more values of the answer.
#[derive(Clone)]
pub struct ObservedEmbeddingClient {
    next: Arc<dyn EmbeddingClient>,
    telemetry: Option<Telemetry>,
}

impl ObservedEmbeddingClient {
    /// Tells about this client, with the switches of the process.
    pub fn new(next: impl EmbeddingClient + 'static) -> Self {
        Self::from_shared(Arc::new(next))
    }

    /// The same for a client that others use too.
    #[must_use]
    pub fn from_shared(next: Arc<dyn EmbeddingClient>) -> Self {
        Self {
            next,
            telemetry: None,
        }
    }

    /// Uses these switches and not the ones of the process.
    #[must_use]
    pub fn with_telemetry(mut self, telemetry: Telemetry) -> Self {
        self.telemetry = Some(telemetry);
        self
    }

    fn start(&self, telemetry: &Telemetry, options: &EmbeddingOptions) -> Operation {
        let info = self.next.info();
        let model = options.model.as_deref().filter(|model| !model.is_empty());
        let operation = Operation::start(
            telemetry,
            &Start {
                operation: names::operation::EMBEDDINGS,
                provider: info.provider.as_deref().unwrap_or_default(),
                model: model.or(info.default_model.as_deref()),
                address: info.url.as_deref(),
                ..Start::default()
            },
        );
        let dimensions = options.dimensions.or(info.default_dimensions);
        if let Some(dimensions) = dimensions {
            operation.span().record(names::DIMENSION_COUNT, dimensions);
        }
        show(
            &operation,
            names::REQUEST_PROPERTIES,
            &options.additional_properties,
        );
        operation
    }
}

impl EmbeddingClient for ObservedEmbeddingClient {
    fn embed<'a>(
        &'a self,
        inputs: &'a [Content],
        options: &'a EmbeddingOptions,
    ) -> BoxFuture<'a, Result<Embeddings>> {
        let telemetry = self.telemetry.as_ref();
        let telemetry = telemetry.unwrap_or_else(|| Telemetry::process());
        if !telemetry.is_on() {
            return self.next.embed(inputs, options);
        }
        Box::pin(async move {
            let mut operation = self.start(telemetry, options);
            let span = operation.span().clone();
            // A client can work before somebody waits for its future, so the call is inside too.
            let work = async { self.next.embed(inputs, options).await };
            let answer = work.instrument(span).await;
            operation.stop_clock();
            match &answer {
                Ok(embeddings) => {
                    let usage = embeddings.usage.as_ref();
                    if let Some(tokens) = usage.and_then(|usage| usage.get(UsageDetails::INPUT)) {
                        operation.used(&UsageDetails::new().with(UsageDetails::INPUT, tokens));
                    }
                    show(
                        &operation,
                        names::RESPONSE_PROPERTIES,
                        &embeddings.additional_properties,
                    );
                }
                Err(error) => operation.failed(error),
            }
            answer
        })
    }

    fn info(&self) -> EmbeddingClientInfo {
        self.next.info()
    }
}

/// Writes values of the caller or of the service into the span. They can be private.
fn show(operation: &Operation, name: &'static str, values: &JsonMap) {
    let telemetry = operation.telemetry();
    let span = operation.span();
    if telemetry.is_sensitive() && !values.is_empty() && telemetry.sink().is_recording(span) {
        span.record(name, Value::Object(values.clone()).to_string());
    }
}

/// An embedding client that writes a log line when a request starts and when it ends.
///
/// The lines are as the ones of [`LoggedClient`](crate::LoggedClient). The last line has the number of the embeddings.
#[derive(Clone)]
pub struct LoggedEmbeddingClient {
    next: Arc<dyn EmbeddingClient>,
    telemetry: Option<Telemetry>,
}

impl LoggedEmbeddingClient {
    /// Writes about this client, with the switches of the process.
    pub fn new(next: impl EmbeddingClient + 'static) -> Self {
        Self::from_shared(Arc::new(next))
    }

    /// The same for a client that others use too.
    #[must_use]
    pub fn from_shared(next: Arc<dyn EmbeddingClient>) -> Self {
        Self {
            next,
            telemetry: None,
        }
    }

    /// Uses these switches and not the ones of the process.
    #[must_use]
    pub fn with_telemetry(mut self, telemetry: Telemetry) -> Self {
        self.telemetry = Some(telemetry);
        self
    }
}

impl EmbeddingClient for LoggedEmbeddingClient {
    fn embed<'a>(
        &'a self,
        inputs: &'a [Content],
        options: &'a EmbeddingOptions,
    ) -> BoxFuture<'a, Result<Embeddings>> {
        Box::pin(async move {
            let telemetry = self.telemetry.as_ref();
            let telemetry = telemetry.unwrap_or_else(|| Telemetry::process());
            let mut watch = Watch::start("Request for embeddings", telemetry, || parts(inputs));
            let answer = self.next.embed(inputs, options).await;
            match &answer {
                Ok(embeddings) => watch.counted(embeddings.len()),
                Err(error) => watch.failed(error),
            }
            answer
        })
    }

    fn info(&self) -> EmbeddingClientInfo {
        self.next.info()
    }
}

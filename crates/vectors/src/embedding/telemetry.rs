//! Logs and spans of embedding requests.

use std::sync::Arc;
use std::time::Instant;

use agent_framework_core::BoxFuture;
use agent_framework_types::{Content, Result, UsageDetails};
use serde_json::{Value, json};
use tracing::field::{Empty, display};
use tracing::{Instrument, Level, Span, debug, enabled, info_span, trace, warn};

use super::{EmbeddingClient, EmbeddingClientInfo, EmbeddingOptions, Embeddings};

/// If a span can hold values of the caller.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TelemetryContent {
    /// Only names, numbers and times.
    #[default]
    Hidden,
    /// Also the options of the provider and the more values of the answer. They can be private.
    Sensitive,
}

pub(super) struct Logged {
    pub(super) next: Arc<dyn EmbeddingClient>,
}

impl EmbeddingClient for Logged {
    fn embed<'a>(
        &'a self,
        inputs: &'a [Content],
        options: &'a EmbeddingOptions,
    ) -> BoxFuture<'a, Result<Embeddings>> {
        Box::pin(async move {
            if enabled!(Level::TRACE) {
                let inputs = json!(inputs);
                let options = json!(options);
                trace!(%inputs, %options, "The embedding request starts.");
            } else {
                debug!("The embedding request starts.");
            }
            let answer = self.next.embed(inputs, options).await;
            match &answer {
                Ok(embeddings) => debug!(count = embeddings.len(), "The embeddings are ready."),
                Err(error) => warn!(%error, "The embedding request failed."),
            }
            answer
        })
    }

    fn info(&self) -> EmbeddingClientInfo {
        self.next.info()
    }
}

pub(super) struct Traced {
    pub(super) next: Arc<dyn EmbeddingClient>,
    pub(super) content: TelemetryContent,
}

impl Traced {
    fn span(&self, options: &EmbeddingOptions) -> Span {
        let info = self.next.info();
        let model = options.model.as_ref().or(info.default_model.as_ref());
        let model = model.map_or("unknown", String::as_str);
        let span = info_span!(
            "embeddings",
            otel.name = format!("embeddings {model}"),
            otel.kind = "client",
            otel.status_code = Empty,
            gen_ai.operation.name = "embeddings",
            gen_ai.provider.name = info.provider.as_deref().unwrap_or("unknown"),
            gen_ai.request.model = model,
            gen_ai.request.choice.count = 1,
            gen_ai.embeddings.dimension.count = Empty,
            gen_ai.usage.input_tokens = Empty,
            gen_ai.client.operation.duration = Empty,
            server.address = Empty,
            server.port = Empty,
            error.r#type = Empty,
            agent_framework.request.additional_properties = Empty,
            agent_framework.response.additional_properties = Empty,
        );
        if let Some(dimensions) = options.dimensions.or(info.default_dimensions) {
            span.record("gen_ai.embeddings.dimension.count", dimensions);
        }
        if let Some((host, port)) = info.url.as_deref().and_then(host_and_port) {
            span.record("server.address", host);
            span.record("server.port", port);
        }
        if self.content == TelemetryContent::Sensitive {
            let properties = Value::Object(options.additional_properties.clone());
            span.record(
                "agent_framework.request.additional_properties",
                display(properties),
            );
        }
        span
    }
}

impl EmbeddingClient for Traced {
    fn embed<'a>(
        &'a self,
        inputs: &'a [Content],
        options: &'a EmbeddingOptions,
    ) -> BoxFuture<'a, Result<Embeddings>> {
        let span = self.span(options);
        let record = span.clone();
        let work = async move {
            let start = Instant::now();
            let answer = self.next.embed(inputs, options).await;
            record.record(
                "gen_ai.client.operation.duration",
                start.elapsed().as_secs_f64(),
            );
            match &answer {
                Ok(embeddings) => {
                    let usage = embeddings.usage.as_ref();
                    if let Some(tokens) = usage.and_then(|usage| usage.get(UsageDetails::INPUT)) {
                        record.record("gen_ai.usage.input_tokens", tokens);
                    }
                    if self.content == TelemetryContent::Sensitive {
                        let properties = Value::Object(embeddings.additional_properties.clone());
                        record.record(
                            "agent_framework.response.additional_properties",
                            display(properties),
                        );
                    }
                }
                Err(error) => {
                    record.record("error.type", display(format_args!("{:?}", error.kind())));
                    record.record("otel.status_code", "ERROR");
                    warn!(%error, "gen_ai.client.operation.exception");
                }
            }
            answer
        };
        Box::pin(work.instrument(span))
    }

    fn info(&self) -> EmbeddingClientInfo {
        self.next.info()
    }
}

/// The host and the port of an address. A user name, a password, the path and the query stay out: they can be secret.
fn host_and_port(url: &str) -> Option<(&str, u16)> {
    let (scheme, rest) = url.split_once("://")?;
    let place = rest.split(['/', '?', '#']).next()?;
    let place = place.rsplit_once('@').map_or(place, |(_, place)| place);
    let default = if scheme == "http" { 80 } else { 443 };
    // An IPv6 address has colons inside of its brackets.
    let after_host = place.rfind(']').map_or(0, |end| end + 1);
    let (host, port) = match place.get(after_host..)?.rfind(':') {
        Some(colon) => {
            let colon = after_host + colon;
            (place.get(..colon)?, place.get(colon + 1..)?.parse().ok()?)
        }
        None => (place, default),
    };
    (!host.is_empty()).then_some((host, port))
}

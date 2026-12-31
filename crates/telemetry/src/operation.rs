//! One request to a model or to an embedding service: its span, its time and its measurements.

use std::time::Instant;

use agent_framework_core::StopReason;
use agent_framework_core::telemetry::metrics::{OPERATION_DURATION, TOKEN_USAGE};
use agent_framework_core::telemetry::{
    Amount, Conventions, Metric, MetricAttributes, Origin, Telemetry, error_name, names,
};
use agent_framework_core::types::{Error, ErrorKind, UsageDetails};
use serde_json::json;
use tracing::Span;
use tracing::field::Empty;

use crate::usage;

/// The name of a provider or of a model that nobody told.
pub(crate) const UNKNOWN: &str = "unknown";

/// What is known before the request.
#[derive(Default)]
pub(crate) struct Start<'a> {
    /// `chat` or `embeddings`.
    pub operation: &'static str,
    /// The start of the name of the span, when it is not the operation.
    pub label: Option<&'static str>,
    pub provider: &'a str,
    pub model: Option<&'a str>,
    /// A host or a whole address.
    pub address: Option<&'a str>,
    /// How many answers the request asks for.
    pub choices: Option<u32>,
}

/// Tells about one request. When it is dropped, the time and the tokens are measured and the span ends. So it ends one time on every
/// way out.
pub(crate) struct Operation {
    span: Span,
    telemetry: Telemetry,
    name: &'static str,
    label: &'static str,
    provider: String,
    model: String,
    response_model: Option<String>,
    host: Option<String>,
    port: Option<u16>,
    start: Instant,
    /// The time, when the work ended before the drop.
    seconds: Option<f64>,
    error: Option<String>,
    usage: Option<UsageDetails>,
}

impl Start<'_> {
    fn label(&self) -> &'static str {
        self.label.unwrap_or(self.operation)
    }

    fn model(&self) -> &str {
        let model = self.model.filter(|model| !model.is_empty());
        model.unwrap_or(UNKNOWN)
    }

    fn provider(&self) -> &str {
        let provider = Some(self.provider).filter(|name| !name.is_empty());
        provider.unwrap_or(UNKNOWN)
    }

    /// Only the span, for work that is not measured.
    pub(crate) fn span(&self, telemetry: &Telemetry) -> Span {
        let (host, port) = place(self.address);
        let (label, model) = (self.label(), self.model());
        // Safe in a span: `label` is the name of the operation.
        let span = tracing::info_span!(
            "gen_ai.request",
            otel.name = format_args!("{label} {model}"),
            otel.kind = "internal",
            otel.status_code = Empty,
            otel.status_description = Empty,
            gen_ai.operation.name = self.operation,
            gen_ai.provider.name = Empty,
            gen_ai.system = Empty,
            gen_ai.request.model = model,
            gen_ai.request.choice.count = self.choices.map(i64::from),
            gen_ai.request.stream = Empty,
            gen_ai.request.seed = Empty,
            gen_ai.request.temperature = Empty,
            gen_ai.request.top_p = Empty,
            gen_ai.request.top_k = Empty,
            gen_ai.request.max_tokens = Empty,
            gen_ai.request.stop_sequences = Empty,
            gen_ai.request.frequency_penalty = Empty,
            gen_ai.request.presence_penalty = Empty,
            openai.api.type = Empty,
            gen_ai.conversation.id = Empty,
            gen_ai.input.messages = Empty,
            gen_ai.system_instructions = Empty,
            gen_ai.output.messages = Empty,
            gen_ai.response.id = Empty,
            gen_ai.response.model = Empty,
            gen_ai.response.finish_reasons = Empty,
            gen_ai.response.time_to_first_chunk = Empty,
            gen_ai.usage.input_tokens = Empty,
            gen_ai.usage.output_tokens = Empty,
            gen_ai.usage.cache_creation.input_tokens = Empty,
            gen_ai.usage.cache_read.input_tokens = Empty,
            gen_ai.usage.reasoning.output_tokens = Empty,
            gen_ai.usage.input_audio_tokens = Empty,
            gen_ai.usage.input_text_tokens = Empty,
            gen_ai.usage.output_audio_tokens = Empty,
            gen_ai.usage.output_text_tokens = Empty,
            gen_ai.output.type = Empty,
            gen_ai.request.image.width = Empty,
            gen_ai.request.image.height = Empty,
            gen_ai.realtime.session_kind = Empty,
            gen_ai.realtime.voice = Empty,
            gen_ai.realtime.output_modalities = Empty,
            gen_ai.realtime.received_modalities = Empty,
            gen_ai.tool.definitions = Empty,
            gen_ai.embeddings.dimension.count = Empty,
            agent_framework.request.additional_properties = Empty,
            agent_framework.response.additional_properties = Empty,
            server.address = host.as_deref(),
            // `OpenTelemetry` has only numbers with a sign. Another one becomes a text.
            server.port = port.map(i64::from),
            error.type = Empty,
        );
        span.record(provider_key(telemetry), self.provider());
        span
    }
}

impl Operation {
    pub(crate) fn start(telemetry: &Telemetry, start: &Start<'_>) -> Self {
        let (host, port) = place(start.address);
        Self {
            span: start.span(telemetry),
            telemetry: telemetry.clone(),
            name: start.operation,
            label: start.label(),
            provider: start.provider().to_owned(),
            model: start.model().to_owned(),
            response_model: None,
            host,
            port,
            start: Instant::now(),
            seconds: None,
            error: None,
            usage: None,
        }
    }

    pub(crate) const fn span(&self) -> &Span {
        &self.span
    }

    pub(crate) const fn telemetry(&self) -> &Telemetry {
        &self.telemetry
    }

    pub(crate) fn provider(&self) -> &str {
        &self.provider
    }

    /// When the request started.
    pub(crate) const fn began(&self) -> Instant {
        self.start
    }

    /// The request began before its span.
    #[cfg(feature = "media")]
    pub(crate) const fn set_began(&mut self, start: Instant) {
        self.start = start;
    }

    /// The work is done. What comes now is not a part of its time.
    pub(crate) fn stop_clock(&mut self) {
        self.seconds.get_or_insert(seconds_since(self.start));
    }

    /// Writes down who answered and why the answer ended.
    pub(crate) fn answered(
        &mut self,
        id: Option<&str>,
        model: Option<&str>,
        finish_reason: Option<&str>,
    ) {
        if let Some(id) = id {
            self.span.record(names::RESPONSE_ID, id);
        }
        if let Some(reason) = finish_reason {
            let reasons = json!([reason]).to_string();
            // Safe in a span: `reasons` are words of the protocol.
            self.span.record(names::FINISH_REASONS, reasons);
        }
        if let Some(model) = model.filter(|model| !model.is_empty()) {
            self.span.record(names::RESPONSE_MODEL, model);
            self.response_model = Some(model.to_owned());
            // A client that does not know its model learns it from the answer.
            if self.model == UNKNOWN {
                model.clone_into(&mut self.model);
                self.span.record(names::REQUEST_MODEL, model);
                let name = format!("{} {model}", self.label);
                self.telemetry.sink().rename(&self.span, &name);
            }
        }
    }

    /// Writes down the tokens.
    pub(crate) fn used(&mut self, usage: &UsageDetails) {
        usage::write(&self.span, usage, self.telemetry.conventions());
        self.usage = Some(usage.clone());
    }

    /// Writes down the error that ended the request.
    pub(crate) fn failed(&mut self, error: &Error) {
        self.failed_as(error_name(error), &error.to_string());
    }

    /// The same for an error of the service with a name of its own.
    pub(crate) fn failed_as(&mut self, name: String, text: &str) {
        self.stop_clock();
        self.telemetry.fail(&self.span, &name, text);
        self.error = Some(name);
    }

    /// Somebody may see the messages, and somebody reads them.
    #[cfg(feature = "media")]
    pub(crate) fn shows_content(&self) -> bool {
        self.telemetry.shows_content() && self.telemetry.sink().is_recording(&self.span)
    }

    /// Measures something about this request.
    pub(crate) fn measure(&self, metric: &Metric, seconds: f64, response_model: Option<&str>) {
        let sink = self.telemetry.sink();
        if sink.is_measuring() {
            let attributes = self.attributes(response_model);
            self.span
                .in_scope(|| sink.measure(metric, Amount::Seconds(seconds), &attributes));
        }
    }

    /// The only facts that a measurement may have. An id, an option or a text would make a new line of measurements for each request.
    fn attributes(&self, response_model: Option<&str>) -> MetricAttributes {
        let mut attributes: MetricAttributes = vec![
            (names::OPERATION, self.name.into()),
            (provider_key(&self.telemetry), self.provider.as_str().into()),
            (names::REQUEST_MODEL, self.model.as_str().into()),
        ];
        if let Some(model) = response_model {
            attributes.push((names::RESPONSE_MODEL, model.into()));
        }
        if let Some(host) = &self.host {
            attributes.push((names::SERVER_ADDRESS, host.as_str().into()));
        }
        if let Some(port) = self.port {
            attributes.push((names::SERVER_PORT, port.into()));
        }
        attributes
    }
}

impl Drop for Operation {
    fn drop(&mut self) {
        self.stop_clock();
        let sink = self.telemetry.sink();
        if !sink.is_measuring() {
            return;
        }
        let _here = self.span.enter();
        let mut attributes = self.attributes(self.response_model.as_deref());
        let usage = self.usage.as_ref();
        for (kind, count) in [
            ("input", UsageDetails::INPUT),
            ("output", UsageDetails::OUTPUT),
        ] {
            let count = usage.and_then(|usage| usage.get(count));
            if let Some(count) = count.and_then(|count| u64::try_from(count).ok()) {
                attributes.push((names::TOKEN_TYPE, kind.into()));
                sink.measure(&TOKEN_USAGE, Amount::Tokens(count), &attributes);
                attributes.pop();
            }
        }
        if let Some(error) = self.error.take() {
            attributes.push((names::ERROR_TYPE, error.into()));
        }
        let seconds = self.seconds.unwrap_or_default();
        sink.measure(&OPERATION_DURATION, Amount::Seconds(seconds), &attributes);
    }
}

/// The error that a stream ended with. `None` when its reader closed it: that is no error.
pub(crate) fn fault(error: &Error) -> Option<&Error> {
    let stopped = (error.kind() == ErrorKind::Cancelled)
        .then(|| error.detail::<StopReason>())
        .flatten();
    match stopped {
        Some(reason) if reason.is_closed() => None,
        Some(reason) => Some(reason.error().unwrap_or(error)),
        None => Some(error),
    }
}

pub(crate) fn seconds_since(start: Instant) -> f64 {
    start.elapsed().as_secs_f64()
}

/// The attribute with the provider. Each version of the conventions has its own name, and a span has only one of them.
pub(crate) fn provider_key(telemetry: &Telemetry) -> &'static str {
    match telemetry.conventions() {
        Conventions::Latest => names::PROVIDER_NAME,
        Conventions::Baseline => names::SYSTEM,
    }
}

/// The host and the port. A whole address loses its user, password, path and query: they can hold a key.
pub(crate) fn place(address: Option<&str>) -> (Option<String>, Option<u16>) {
    let Some(address) = address.filter(|address| !address.is_empty()) else {
        return (None, None);
    };
    if !address.contains("://") {
        return (Some(address.to_owned()), None);
    }
    Origin::of(address).map_or((None, None), |origin| {
        (Some(origin.host), Some(origin.port))
    })
}

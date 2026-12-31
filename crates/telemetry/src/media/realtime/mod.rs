//! Live sessions: one span for each answer of the model.

mod answer;
mod words;

use std::sync::Arc;
use std::time::Instant;

use agent_framework_core::telemetry::{Telemetry, error_name, names};
use agent_framework_core::types::Result;
use agent_framework_core::{BoxFuture, StreamWatch};
use agent_framework_media::ServiceInfo;
use agent_framework_media::realtime::{
    ClientMessage, RealtimeClient, RealtimeOptions, RealtimeRequest, RealtimeSession,
    RealtimeStream, ServerMessage,
};
use serde_json::{Value, json};
use tracing::{Instrument as _, Span};

use super::names::{OUTPUT_MODALITIES, REQUEST_OPTIONS, SESSION_KIND, VOICE};
use super::{ObservedMedia, open_options, start};
use crate::operation::{Operation, Start, fault};
use crate::{content, tools};
use answer::Answers;

impl RealtimeClient for ObservedMedia<dyn RealtimeClient> {
    fn info(&self) -> &ServiceInfo {
        self.0.info()
    }

    fn open(&self, request: RealtimeRequest) -> BoxFuture<'_, Result<Arc<dyn RealtimeSession>>> {
        let telemetry = Telemetry::of(&request.call.values);
        if !telemetry.is_on() {
            return self.0.open(request);
        }
        let facts = Facts {
            telemetry: telemetry.clone(),
            info: self.info().clone(),
        };
        Box::pin(async move {
            let began = Instant::now();
            let options = request.options.clone();
            match self.0.open(request).await {
                Ok(next) => Ok(Arc::new(Observed { next, facts }) as Arc<dyn RealtimeSession>),
                Err(error) => {
                    if let Some(error) = fault(&error) {
                        let mut operation = facts.operation(options.as_ref());
                        operation.set_began(began);
                        operation.failed(error);
                    }
                    Err(error)
                }
            }
        })
    }
}

/// What is the same for each span of a session.
#[derive(Clone)]
struct Facts {
    telemetry: Telemetry,
    info: ServiceInfo,
}

impl Facts {
    fn start<'a>(&'a self, options: Option<&'a RealtimeOptions>) -> Start<'a> {
        let model = options.and_then(|options| options.model.as_deref());
        Start {
            operation: names::operation::CHAT,
            label: Some("realtime"),
            ..start(&self.info, model)
        }
    }

    /// An answer of the model, with the options that count when it begins.
    fn operation(&self, options: Option<&RealtimeOptions>) -> Operation {
        let operation = Operation::start(&self.telemetry, &self.start(options));
        operation.span().record(names::STREAM, true);
        if let Some(options) = options {
            show(&operation, options);
        }
        operation
    }

    /// A message of the program with something private in it, when somebody may see that.
    fn sent(&self, message: &ClientMessage, options: Option<&RealtimeOptions>) -> Option<Span> {
        if !self.telemetry.shows_content() {
            return None;
        }
        let words = words::sent(&message.action)?;
        let span = self.start(options).span(&self.telemetry);
        if self.telemetry.sink().is_recording(&span) {
            // Safe in a span: `json` is here only when the switch for private data is on.
            span.record(names::INPUT_MESSAGES, json!([words]).to_string());
        }
        Some(span)
    }
}

fn show(operation: &Operation, options: &RealtimeOptions) {
    let span = operation.span();
    span.record(SESSION_KIND, options.kind.as_str());
    if let Some(most) = options.max_output_tokens {
        span.record(names::MAX_TOKENS, i64::from(most));
    }
    if let Some(voice) = &options.voice {
        // Safe in a span: `voice` is the name of a voice.
        span.record(VOICE, voice);
    }
    if !options.output_modalities.is_empty() {
        let modalities = Value::from(options.output_modalities.clone());
        // Safe in a span: `modalities` are words of the protocol.
        span.record(OUTPUT_MODALITIES, modalities.to_string());
    }
    let tools = options.tools.as_deref().unwrap_or_default();
    if !operation.shows_content() {
        if let Some(tools) = tools::names(tools) {
            // Safe in a span: `tools` has only types and names.
            span.record(names::TOOL_DEFINITIONS, tools);
        }
        return;
    }
    if let Some(tools) = tools::definitions(tools) {
        // Safe in a span: `tools` is here only when the switch for private data is on.
        span.record(names::TOOL_DEFINITIONS, tools);
    }
    if let Some(text) = options
        .instructions
        .as_ref()
        .filter(|text| !text.is_empty())
    {
        let instructions = content::instructions(std::slice::from_ref(text));
        // Safe in a span: `instructions` is here only when the switch for private data is on.
        span.record(names::SYSTEM_INSTRUCTIONS, instructions);
    }
    if let Some(options) = open_options(&options.extra) {
        // Safe in a span: `options` is here only when the switch for private data is on.
        span.record(REQUEST_OPTIONS, options);
    }
}

struct Observed {
    next: Arc<dyn RealtimeSession>,
    facts: Facts,
}

impl RealtimeSession for Observed {
    fn options(&self) -> Option<Arc<RealtimeOptions>> {
        self.next.options()
    }

    fn send(&self, message: ClientMessage) -> BoxFuture<'_, Result<()>> {
        let options = self.next.options();
        let Some(span) = self.facts.sent(&message, options.as_deref()) else {
            return self.next.send(message);
        };
        Box::pin(async move {
            let work = span.in_scope(|| self.next.send(message));
            let sent = work.instrument(span.clone()).await;
            if let Some(error) = sent.as_ref().err().and_then(fault) {
                let telemetry = &self.facts.telemetry;
                telemetry.fail(&span, &error_name(error), &error.to_string());
            }
            sent
        })
    }

    fn receive(&self) -> RealtimeStream {
        let answers = Answers::new(self.facts.clone(), Arc::clone(&self.next));
        self.next.receive().watch(Watch(answers))
    }

    fn close(&self) -> BoxFuture<'_, Result<()>> {
        self.next.close()
    }
}

/// When the reader leaves early, the drop ends the answers that are open.
struct Watch(Answers);

impl StreamWatch<ServerMessage, ()> for Watch {
    fn update(&mut self, message: ServerMessage) -> BoxFuture<'_, Result<ServerMessage>> {
        self.0.see(&message);
        Box::pin(std::future::ready(Ok(message)))
    }

    fn end(&mut self, end: Result<()>) -> BoxFuture<'_, Result<()>> {
        if let Some(error) = end.as_ref().err().and_then(fault) {
            self.0.fail(error);
        }
        Box::pin(std::future::ready(end))
    }
}

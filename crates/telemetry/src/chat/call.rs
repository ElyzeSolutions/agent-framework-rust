//! One request to a model.

use std::time::Instant;

use agent_framework_core::telemetry::metrics::{TIME_PER_OUTPUT_CHUNK, TIME_TO_FIRST_CHUNK};
use agent_framework_core::telemetry::{MessageEvent, Telemetry, names};
use agent_framework_core::types::{
    ChatResponse, ChatResponseJoiner, ChatResponseUpdate, Content, Error, Raw, Result,
};
use agent_framework_core::{ChatRequest, ClientInfo, Delivery, StopToken};
use serde_json::{Map, Value};
use tracing::Span;

use crate::agent::stopped;
use crate::operation::{Operation, Start, fault, seconds_since};
use crate::record::{RunRecord, TelemetryConversation};
use crate::{content, events, settings};

/// Tells about one request. When it is dropped before [`ChatCall::end`], the reader left early: then the parts so far count.
pub(super) struct ChatCall {
    operation: Operation,
    run: Option<RunRecord>,
    /// Somebody may see the messages, and somebody reads them.
    has_content: bool,
    is_streamed: bool,
    last_part: Option<Instant>,
    stop: StopToken,
    /// The parts so far. `None` after the end.
    parts: Option<ChatResponseJoiner>,
}

impl ChatCall {
    pub(super) fn start(telemetry: &Telemetry, info: &ClientInfo, request: &ChatRequest) -> Self {
        let parent = Span::current().id();
        let options = &request.options;
        let operation = Operation::start(
            telemetry,
            &Start {
                operation: names::operation::CHAT,
                provider: &info.provider,
                model: options.model.as_deref().or(info.model.as_deref()),
                address: info.server_address.as_deref(),
                choices: Some(1),
                ..Start::default()
            },
        );
        let span = operation.span();
        settings::write(span, options);
        let is_streamed = request.delivery == Delivery::Streamed;
        if is_streamed {
            span.record(names::STREAM, true);
        }
        let values = &request.call.values;
        if let Some(conversation) = values.get::<TelemetryConversation>() {
            // Safe in a span: `conversation` is an id.
            span.record(names::CONVERSATION_ID, conversation.as_str());
        }
        let run = values.get::<RunRecord>().cloned();
        let has_content = telemetry.is_sensitive()
            && request.messages.visible().next().is_some()
            && telemetry.sink().is_recording(span);
        let call = Self {
            operation,
            run,
            has_content,
            is_streamed,
            last_part: None,
            stop: request.call.stop.clone(),
            parts: Some(ChatResponseJoiner::new()),
        };
        if has_content {
            let texts = content::instruction_texts(options.instructions.as_ref());
            call.show_request(request, &texts);
            if let Some(run) = call.run.as_ref().filter(|_| telemetry.shows_content()) {
                run.set_instructions(&texts, parent.as_ref());
            }
        }
        call
    }

    pub(super) const fn span(&self) -> &Span {
        self.operation.span()
    }

    fn show_request(&self, request: &ChatRequest, instructions: &[String]) {
        let telemetry = self.operation.telemetry();
        if telemetry.sends_message_events() {
            let provider = self.operation.provider();
            let messages = request.messages.visible();
            self.send(events::of_request(provider, instructions, messages));
        }
        if telemetry.shows_content() {
            let messages = content::messages(request.messages.visible(), None);
            // Safe in a span: `messages` is here only when the switch for private data is on.
            self.span().record(names::INPUT_MESSAGES, messages);
            if !instructions.is_empty() {
                let instructions = content::instructions(instructions);
                // Safe in a span: `instructions` is here only when the switch for private data is on.
                self.span().record(names::SYSTEM_INSTRUCTIONS, instructions);
            }
        }
    }

    fn send(&self, events: Vec<MessageEvent>) {
        let sink = self.operation.telemetry().sink();
        self.span()
            .in_scope(|| events.into_iter().for_each(|event| sink.send(event)));
    }

    /// Remembers what an update says about the whole answer.
    pub(super) fn update(&mut self, update: &ChatResponseUpdate) {
        let Some(parts) = &mut self.parts else {
            return;
        };
        let usage = |content: &&Content| content.as_usage().is_some();
        let contents = if self.has_content {
            update.contents.clone()
        } else {
            update.contents.iter().filter(usage).cloned().collect()
        };
        let known = ChatResponseUpdate {
            role: update.role.clone(),
            message_id: update.message_id.clone(),
            merge_mode: update.merge_mode,
            response_id: update.response_id.clone(),
            model: update.model.clone(),
            finish_reason: update.finish_reason.clone(),
            ..ChatResponseUpdate::new(contents)
        };
        // Parts that do not join end the request with an error of its own.
        let _ = parts.push(known);
        if self.is_streamed {
            self.measure_part();
        }
    }

    /// Measures how long the reader waited for this part.
    fn measure_part(&mut self) {
        let now = Instant::now();
        let last = self.last_part.replace(now);
        let known = self.parts.as_ref().map(ChatResponseJoiner::response);
        let model = known.and_then(|answer| answer.model.as_deref());
        if let Some(last) = last {
            let seconds = now.duration_since(last).as_secs_f64();
            let metric = &TIME_PER_OUTPUT_CHUNK;
            self.operation.measure(metric, seconds, model);
        } else {
            let seconds = seconds_since(self.operation.began());
            self.span().record(names::TIME_TO_FIRST_CHUNK, seconds);
            self.operation.measure(&TIME_TO_FIRST_CHUNK, seconds, model);
        }
    }

    /// Writes down how the request ended.
    pub(super) fn end(&mut self, end: &Result<ChatResponse>) {
        self.operation.stop_clock();
        match end {
            Ok(response) => {
                self.parts = None;
                self.answered(response);
            }
            // When the reader closed the stream, the drop tells about the parts so far.
            Err(error) => {
                if let Some(error) = fault(error) {
                    self.failed(error);
                }
            }
        }
    }

    fn failed(&mut self, error: &Error) {
        self.parts = None;
        self.operation.failed(error);
    }

    fn answered(&mut self, response: &ChatResponse) {
        let given = response.finish_reason.as_ref();
        let given = given.map(agent_framework_core::types::FinishReason::as_str);
        let reason = given.or_else(|| raw_finish_reason(&response.raw));
        self.operation.answered(
            response.response_id.as_deref(),
            response.model.as_deref(),
            reason,
        );
        if let Some(usage) = &response.usage_details {
            self.operation.used(usage);
        }
        if let Some(run) = &self.run {
            run.add(response);
        }
        if !self.has_content || response.messages.is_empty() {
            return;
        }
        let telemetry = self.operation.telemetry();
        if telemetry.sends_message_events() {
            let provider = self.operation.provider();
            self.send(events::of_answer(provider, &response.messages, reason));
        }
        if telemetry.shows_content() {
            let messages = content::messages(&response.messages, reason);
            // Safe in a span: `messages` is here only when the switch for private data is on.
            self.span().record(names::OUTPUT_MESSAGES, messages);
        }
    }
}

impl Drop for ChatCall {
    fn drop(&mut self) {
        let Some(parts) = self.parts.take() else {
            return;
        };
        self.operation.stop_clock();
        if let Some(reason) = self.stop.reason().filter(|reason| !reason.is_closed()) {
            self.failed(&stopped(&reason));
        } else if let Ok(response) = parts.finish() {
            self.answered(&response);
        }
    }
}

/// The reason of the end in the object of the provider, when the answer itself has none. Only a text counts.
fn raw_finish_reason(raw: &Raw) -> Option<&str> {
    const KEY: &str = "finish_reason";
    let value = raw.get::<Value>().and_then(|value| value.get(KEY));
    let value = value.or_else(|| raw.get::<Map<String, Value>>()?.get(KEY));
    value?.as_str().filter(|reason| !reason.is_empty())
}

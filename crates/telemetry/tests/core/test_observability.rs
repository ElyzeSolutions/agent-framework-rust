//! `test_observability.py`: the requests to models, and the runs of an agent without a model.

mod agents;
mod agents_ends;
mod agents_instructions;
mod chat;
mod embeddings;
mod errors;
mod instructions;
mod measurements;
mod messages;
mod places;
mod pulls;
mod response;
mod small_agent;
mod tool_definitions;

use agent_framework_core::telemetry::Telemetry;
use agent_framework_core::types::{
    ChatResponse, ChatResponseUpdate, Content, FinishReason, Message, Result, UsageDetails,
};
use agent_framework_core::{
    ChatClient, ChatOptions, ChatRequest, ClientInfo, Delivery, Instructions,
};
use agent_framework_telemetry::ObservedClient;
use agent_framework_testkit::{FakeClient, Recorder, Recording, Reply, SpanRecord};
use futures_util::StreamExt as _;

/// The program allows private data.
const SENSITIVE: &[(&str, &str)] = &[("ENABLE_SENSITIVE_DATA", "true")];
/// The same with the baseline of the conventions.
const BASELINE: &[(&str, &str)] = &[
    ("ENABLE_SENSITIVE_DATA", "true"),
    ("OTEL_SEMCONV_STABILITY_OPT_IN", ""),
];

/// The model of the Python tests: a whole answer has tokens and no reason of the end, a stream has two parts and a reason.
fn model() -> FakeClient {
    client(Reply::decide(|request: &ChatRequest| {
        if request.delivery == Delivery::Whole {
            return Reply::Whole(test_response());
        }
        let first = said("Hello");
        let mut last = said(" world");
        last.finish_reason = Some(FinishReason::STOP);
        Reply::Updates(vec![first, last])
    }))
}

/// A model with one answer.
fn client(reply: impl Into<Reply>) -> FakeClient {
    FakeClient::new([reply.into()]).with_info(ClientInfo {
        provider: "test_provider".into(),
        server_address: Some("test.example.com".to_owned()),
        ..ClientInfo::default()
    })
}

fn test_response() -> ChatResponse {
    let usage = UsageDetails::new()
        .with(UsageDetails::INPUT, 10)
        .with(UsageDetails::OUTPUT, 20);
    ChatResponse {
        usage_details: Some(usage),
        ..answer("Test response")
    }
}

fn answer(text: &str) -> ChatResponse {
    ChatResponse::new(vec![Message::assistant(text)])
}

fn said(text: &str) -> ChatResponseUpdate {
    agent_framework_testkit::update(vec![Content::text(text)])
}

fn test_model() -> ChatOptions {
    ChatOptions {
        model: Some("Test".to_owned()),
        ..ChatOptions::default()
    }
}

/// Telemetry that a test reads.
struct Probe {
    recording: Recording,
    telemetry: Telemetry,
}

impl Probe {
    fn new(switches: &[(&str, &str)]) -> Self {
        Self::of(Recorder::start(), switches)
    }

    fn of(recording: Recording, switches: &[(&str, &str)]) -> Self {
        let telemetry = recording.telemetry(switches).unwrap();
        Self {
            recording,
            telemetry,
        }
    }

    fn request(&self, options: ChatOptions, is_streamed: bool) -> ChatRequest {
        let messages = vec![Message::user("Test message")];
        self.request_with(messages, options, is_streamed)
    }

    fn request_with(
        &self,
        messages: Vec<Message>,
        options: ChatOptions,
        is_streamed: bool,
    ) -> ChatRequest {
        let delivery = if is_streamed {
            Delivery::Streamed
        } else {
            Delivery::Whole
        };
        let mut request = ChatRequest::new(messages, options).with_delivery(delivery);
        request.call.values = request.call.values.with(self.telemetry.clone());
        request
    }

    /// Sends one request, reads all of it and gives its span.
    async fn span(
        &self,
        client: FakeClient,
        options: ChatOptions,
        is_streamed: bool,
    ) -> SpanRecord {
        let request = self.request(options, is_streamed);
        run(client, request).await.unwrap();
        self.chat()
    }

    /// The span of the only request.
    fn chat(&self) -> SpanRecord {
        let spans = self.recording.spans();
        let mut chats = spans
            .into_iter()
            .filter(|span| span.name.starts_with("chat"));
        let chat = chats.next().unwrap();
        assert!(chats.next().is_none());
        assert!(chat.is_closed);
        chat
    }
}

/// Reads each part of the answer, and then the whole answer.
async fn run(client: impl ChatClient + 'static, request: ChatRequest) -> Result<ChatResponse> {
    let mut stream = ObservedClient::new(client).respond(request);
    while let Some(update) = stream.next().await {
        update?;
    }
    stream.finish().await
}

/// Sends messages and gives the span, for tests about their JSON.
async fn span_of(messages: Vec<Message>, instructions: Option<&str>) -> (Probe, SpanRecord) {
    let probe = Probe::new(SENSITIVE);
    let options = ChatOptions {
        instructions: instructions.map(|text| Instructions::Text(text.to_owned())),
        ..test_model()
    };
    let request = probe.request_with(messages, options, false);
    run(model(), request).await.unwrap();
    let span = probe.chat();
    (probe, span)
}

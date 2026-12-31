//! Small parts for the tests.

use agent_framework_core::telemetry::Telemetry;
use agent_framework_core::types::{ChatResponseUpdate, Message, Result};
use agent_framework_core::{ChatClient, ChatOptions, ChatRequest, Delivery, ResponseStream};
use agent_framework_testkit::{Recorder, Recording};
use futures_util::StreamExt as _;
use tracing::Level;

/// Starts a recorder, with private data or without.
pub fn record(is_sensitive: bool) -> (Recording, Telemetry) {
    let recording = Recorder::start();
    let switch = if is_sensitive { "true" } else { "false" };
    let telemetry = recording.telemetry(&[("ENABLE_SENSITIVE_DATA", switch)]);
    let telemetry = telemetry.unwrap();
    (recording, telemetry)
}

pub fn request(
    telemetry: &Telemetry,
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
    request.call.values = request.call.values.with(telemetry.clone());
    request
}

/// Asks one question and reads each part and the end.
pub async fn ask(client: &dyn ChatClient, request: ChatRequest) -> Result<()> {
    read(client.respond(request)).await
}

pub async fn read<U: Send + 'static, F: Send + 'static>(
    mut stream: ResponseStream<U, F>,
) -> Result<()> {
    while let Some(update) = stream.next().await {
        update?;
    }
    stream.finish().await.map(drop)
}

/// The log lines: the level, the text and the other values. The event `exception` is a part of a span and no log line.
pub fn lines(recording: &Recording) -> Vec<(Level, String, String)> {
    let lines = recording.lines().into_iter();
    lines
        .filter(|line| line.message != "exception")
        .map(|line| (line.level, line.message, format!("{:?}", line.fields)))
        .collect()
}

pub fn said(text: &str) -> ChatResponseUpdate {
    agent_framework_testkit::update(vec![text.into()])
}

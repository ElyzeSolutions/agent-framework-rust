//! What the tests of the parsing share.

mod input;
mod request;
mod result;
mod stream;
mod stream_end;
mod stream_items;
mod usage;

use agent_framework_core::AgentStream;
use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, Content, JsonMap, Message, Raw, Result, Role,
};
use agent_framework_hosting_openai::responses::{
    ResponseEvent, ResponseHead, responses_from_run, responses_from_streaming_run,
};
use futures_util::StreamExt as _;
use serde_json::{Value, json};

fn body(json: Value) -> JsonMap {
    match json {
        Value::Object(fields) => fields,
        other => panic!("{other} is no object"),
    }
}

fn answer(contents: Vec<Content>) -> AgentResponse {
    AgentResponse::new(vec![Message::new(Role::ASSISTANT, contents)])
}

fn hello() -> AgentResponse {
    answer(vec![Content::text("hello")])
}

fn payload(result: &AgentResponse) -> Value {
    let head = ResponseHead::new("resp_new", None);
    Value::Object(responses_from_run(result, &head).unwrap())
}

fn refused(result: &AgentResponse) -> String {
    let head = ResponseHead::new("resp_new", None);
    responses_from_run(result, &head).unwrap_err().to_string()
}

fn refusal(text: &str) -> Content {
    Content::text(text).with_property("model_output_kind", "refusal")
}

/// A piece of the assistant.
fn piece(id: Option<&str>, contents: Vec<Content>) -> AgentResponseUpdate {
    AgentResponseUpdate {
        contents,
        role: Some(Role::ASSISTANT),
        message_id: id.map(str::to_owned),
        ..AgentResponseUpdate::default()
    }
}

fn stream_of(pieces: Vec<AgentResponseUpdate>) -> AgentStream {
    results(pieces.into_iter().map(Ok).collect())
}

fn results(pieces: Vec<Result<AgentResponseUpdate>>) -> AgentStream {
    AgentStream::from_updates(
        futures_util::stream::iter(pieces),
        AgentResponse::from_updates,
    )
}

/// A stream whose last answer gets a change.
fn ending(
    pieces: Vec<AgentResponseUpdate>,
    change: impl FnOnce(AgentResponse) -> Result<AgentResponse> + Send + 'static,
) -> AgentStream {
    stream_of(pieces).map_response(change)
}

fn with_raw(raw: Value) -> impl FnOnce(AgentResponse) -> Result<AgentResponse> + Send + 'static {
    move |answer| {
        Ok(AgentResponse {
            raw: Raw::new(raw),
            ..answer
        })
    }
}

async fn events(run: AgentStream) -> Vec<ResponseEvent> {
    events_of(run, ResponseHead::new("resp_new", None)).await
}

async fn events_of(run: AgentStream, head: ResponseHead) -> Vec<ResponseEvent> {
    responses_from_streaming_run(run, head).collect().await
}

fn types(events: &[ResponseEvent]) -> Vec<&str> {
    events.iter().map(ResponseEvent::name).collect()
}

fn named<'a>(events: &'a [ResponseEvent], name: &str) -> Vec<&'a Value> {
    let events = events.iter().filter(|event| event.name() == name);
    events.map(ResponseEvent::data).collect()
}

/// The events of this name about items that are messages.
fn of_messages<'a>(events: &'a [ResponseEvent], name: &str) -> Vec<&'a Value> {
    let mut events = named(events, name);
    events.retain(|event| event["item"]["type"] == "message");
    events
}

fn deltas(events: &[ResponseEvent]) -> Vec<&str> {
    let events = named(events, "response.output_text.delta");
    events
        .iter()
        .map(|event| event["delta"].as_str().unwrap())
        .collect()
}

fn last(events: &[ResponseEvent]) -> &Value {
    &events.last().unwrap().data()["response"]
}

fn all_text(events: &[ResponseEvent]) -> String {
    events.iter().map(ResponseEvent::to_sse).collect()
}

fn item_types(output: &Value) -> Vec<&str> {
    let items = output.as_array().unwrap().iter();
    items.map(|item| item["type"].as_str().unwrap()).collect()
}

fn general_error() -> Value {
    json!({"code": "server_error", "message": "An internal server error occurred."})
}

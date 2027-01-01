//! Turns the answers of Mistral into answers of the framework.

mod calls;
mod stream;
mod usage;

use std::fmt;
use std::sync::Arc;

use agent_framework_core::confirm_answer;
use agent_framework_core::types::{
    ChatResponse, Content, FinishReason, MergeMode, Message, Raw, Result, Role,
};
use agent_framework_transport::{Body, utc};
use serde_json::Value;

pub(crate) use stream::read as read_stream;

use crate::errors::Failure;

const LONGEST_BODY: usize = 64 * 1024 * 1024;

/// An answer, or one event of a stream, as Mistral sent it. It has what the framework has no field for, for example `logprobs`.
#[derive(Clone, PartialEq)]
pub struct MistralAnswer(pub Arc<Value>);

/// An answer holds the words of a conversation, so only its name is shown.
impl fmt::Debug for MistralAnswer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("MistralAnswer(..)")
    }
}

/// Reads an answer that comes in one piece.
pub(crate) async fn read_whole(
    body: Body,
    failure: Failure,
    asked: Option<Arc<str>>,
) -> Result<ChatResponse> {
    let body = body.read(LONGEST_BODY).await;
    let body = body.map_err(|error| failure.no_answer(error))?;
    let answer = parse(&body, failure)?;
    let choice = first_choice(&answer);
    let mut contents = Vec::new();
    if let Some(message) = choice.and_then(|choice| choice.get("message")) {
        contents = texts(message, false);
        let calls = message.get("tool_calls").and_then(Value::as_array);
        contents.extend(calls.into_iter().flatten().filter_map(calls::whole));
    }
    let response = ChatResponse {
        response_id: field(&answer, "id"),
        model: field(&answer, "model").or_else(|| asked.map(|model| model.to_string())),
        created_at: created_at(&answer),
        finish_reason: choice.and_then(finish_reason),
        usage_details: usage::details(&answer),
        additional_properties: usage::metadata(&answer).unwrap_or_default(),
        ..ChatResponse::new(vec![Message::new(Role::ASSISTANT, contents)])
    };
    let response = ChatResponse {
        raw: Raw::new(MistralAnswer(Arc::new(answer))),
        ..response
    };
    confirm_answer(response, true)
}

/// Reads the JSON of an answer or of an event. Only what the client must understand has to be right.
fn parse(text: &[u8], failure: Failure) -> Result<Value> {
    let value: Value =
        serde_json::from_slice(text).map_err(|error| failure.invalid(&error).with_source(error))?;
    if !value.is_object() {
        return Err(failure.invalid("it is not an object"));
    }
    if let Some(error) = failure.inside(&value) {
        return Err(error);
    }
    let is_right = match value.get("choices") {
        None | Some(Value::Null) => true,
        Some(Value::Array(choices)) => choices.iter().all(Value::is_object),
        Some(_) => false,
    };
    if is_right {
        Ok(value)
    } else {
        Err(failure.invalid("'choices' is not a list of objects"))
    }
}

fn choices(answer: &Value) -> &[Value] {
    let choices = answer.get("choices").and_then(Value::as_array);
    choices.map_or_default(Vec::as_slice)
}

/// The choice with the number 0. A service that leaves the numbers out has it at the first place.
///
/// With the option `n` a service sends other answers too. Nothing of them must come into this one.
fn first_choice(answer: &Value) -> Option<&Value> {
    let is_at = |choice: &Value, place: Option<i64>| match choice.get("index") {
        None | Some(Value::Null) => place.is_none(),
        Some(index) => place.is_some() && index.as_i64() == place,
    };
    let mut places = [Some(0), None].into_iter();
    places.find_map(|place| choices(answer).iter().find(|choice| is_at(choice, place)))
}

/// The texts and the thoughts of a message or of a part of it.
fn texts(message: &Value, streamed: bool) -> Vec<Content> {
    let joined = |content: Content| {
        if streamed {
            content.with_merge_mode(MergeMode::Append)
        } else {
            content
        }
    };
    match message.get("content") {
        Some(Value::String(text)) if !text.is_empty() => vec![joined(Content::text(text))],
        Some(Value::Array(chunks)) => chunks.iter().filter_map(chunk).map(joined).collect(),
        _ => Vec::new(),
    }
}

fn chunk(chunk: &Value) -> Option<Content> {
    match chunk.get("type").and_then(Value::as_str) {
        Some("text") => text(chunk, "text").map(Content::text),
        Some("thinking") => {
            let parts = chunk.get("thinking")?.as_array()?;
            let thoughts: String = parts.iter().filter_map(|part| text(part, "text")).collect();
            Some(thoughts)
                .filter(|thoughts| !thoughts.is_empty())
                .map(Content::reasoning)
        }
        kind => {
            tracing::debug!(kind, "Skipping unsupported response chunk from Mistral");
            None
        }
    }
}

/// A reason that the framework does not know stays as it is, for example `error`.
fn finish_reason(choice: &Value) -> Option<FinishReason> {
    match text(choice, "finish_reason")? {
        "model_length" => Some(FinishReason::LENGTH),
        reason => Some(reason.to_owned().into()),
    }
}

fn created_at(answer: &Value) -> Option<String> {
    utc(answer.get("created")?.as_f64()?)
}

/// A text field. An empty text counts as missing.
fn text<'a>(value: &'a Value, name: &str) -> Option<&'a str> {
    let text = value.get(name)?.as_str()?;
    Some(text).filter(|text| !text.is_empty())
}

fn field(value: &Value, name: &str) -> Option<String> {
    text(value, name).map(str::to_owned)
}

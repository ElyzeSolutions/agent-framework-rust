//! Turns a scripted [`Answer`] into the JSON of the `OpenAI` Responses API: a whole body, or the events of a stream.

mod events;
mod items;
mod response;

use serde_json::{Value, json};

use crate::answer::Answer;

pub(crate) use events::Stream;
use response::Envelope;

/// The body of an answer without a stream, with its HTTP status.
pub(crate) fn whole(answer: &Answer, number: usize, request: &Value) -> (u16, Value) {
    if let Some(error) = &answer.http_error {
        return (
            error.status,
            error_body(&error.code, &error.message, error.status),
        );
    }
    if let Some(failure) = &answer.error_event {
        return (500, error_body(&failure.code, &failure.message, 500));
    }
    if let Some(raw) = &answer.raw {
        let last = raw.events.last().and_then(|event| event.get("response"));
        return (
            200,
            raw.whole.as_ref().or(last).cloned().unwrap_or(Value::Null),
        );
    }
    let envelope = Envelope::new(answer, number, request);
    let output: Vec<Value> = answer
        .items
        .iter()
        .enumerate()
        .map(|(index, item)| items::finished(item, number, index, status(answer, index)))
        .collect();
    (200, envelope.finished(&output))
}

/// The events of an answer with a stream. The outer error is an HTTP status with a body.
pub(crate) fn stream(
    answer: &Answer,
    number: usize,
    request: &Value,
) -> Result<Vec<Value>, (u16, Value)> {
    if let Some(error) = &answer.http_error {
        return Err((
            error.status,
            error_body(&error.code, &error.message, error.status),
        ));
    }
    if let Some(raw) = &answer.raw {
        return Ok(raw.events.clone());
    }
    let envelope = Envelope::new(answer, number, request);
    let mut stream = Stream::default();
    stream.push("response.created", json!({"response": envelope.running()}));
    stream.push(
        "response.in_progress",
        json!({"response": envelope.running()}),
    );
    let mut output = Vec::new();
    for (index, item) in answer.items.iter().enumerate() {
        let done = items::finished(item, number, index, status(answer, index));
        items::play(item, &done, number, index, &mut stream);
        output.push(done);
    }
    if let Some(failure) = &answer.error_event {
        stream.push(
            "error",
            json!({"code": failure.code, "message": failure.message, "param": null}),
        );
        return Ok(stream.into_events());
    }
    stream.push(
        envelope.last_event(),
        json!({"response": envelope.finished(&output)}),
    );
    Ok(stream.into_events())
}

/// The status of an item. An answer that stops early stops inside its last item.
fn status(answer: &Answer, index: usize) -> &'static str {
    if answer.incomplete.is_some() && index + 1 == answer.items.len() {
        "incomplete"
    } else {
        "completed"
    }
}

fn error_body(code: &str, message: &str, status: u16) -> Value {
    let kind = if status >= 500 {
        "server_error"
    } else {
        "invalid_request_error"
    };
    json!({"error": {"code": code, "message": message, "param": null, "type": kind}})
}

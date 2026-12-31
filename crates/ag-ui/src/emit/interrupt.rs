//! The question at the end of a run.

use agent_framework_core::types::{FunctionCall, JsonMap};
use serde_json::{Value, json};

use super::approval_schema;
use crate::json::{first, first_text};
use crate::protocol::{Event, EventKind, Interrupt, Outcome};

/// The question about one call. Without `arguments` the person can only say yes or no.
pub(crate) fn approval_interrupt(
    id: &str,
    call: &FunctionCall,
    arguments: Option<&JsonMap>,
) -> JsonMap {
    let name = Some(call.name.as_str()).filter(|name| !name.is_empty());
    let request = json!({
        "type": "function_approval_request",
        "function_call": {"call_id": call.call_id, "name": call.name, "arguments": call.arguments_map()},
    });
    let mut metadata = request.as_object().cloned().unwrap_or_default();
    metadata.insert("value".to_owned(), request);
    JsonMap::from_iter([
        ("id".to_owned(), id.into()),
        ("reason".to_owned(), "tool_call".into()),
        (
            "message".to_owned(),
            format!("Approve running {}?", name.unwrap_or("this tool")).into(),
        ),
        ("toolCallId".to_owned(), call.call_id.as_str().into()),
        ("responseSchema".to_owned(), approval_schema(arguments)),
        ("metadata".to_owned(), json!({"agent_framework": metadata})),
    ])
}

/// Reads a question that has the form of the protocol or an old one. Without an id nobody can answer: then it is none.
#[must_use]
pub fn canonical_interrupt(fields: &JsonMap) -> Option<Interrupt> {
    let id = first_text(fields, &["id", "interruptId"])?;
    let value = fields.get("value");
    let inner = value.and_then(Value::as_object);
    let call = inner.and_then(|value| first(value, &["function_call", "functionCall"]));
    let text = |names: &[&str]| first(fields, names)?.as_str().map(str::to_owned);
    let is_call = inner.is_some_and(|value| {
        value
            .get("type")
            .is_some_and(|kind| kind == "function_approval_request")
            || value
                .get("function_call")
                .is_some_and(crate::json::is_filled)
    });
    let reason = text(&["reason"]).unwrap_or_else(|| {
        let reason = if is_call {
            "tool_call"
        } else {
            "input_required"
        };
        reason.to_owned()
    });
    let call_id = || first_text(call?.as_object()?, &["call_id", "callId"]);
    let schema = first(fields, &["responseSchema", "response_schema"]);
    Some(Interrupt {
        id,
        reason,
        message: text(&["message"]).or_else(|| message_of(value?)),
        tool_call_id: first_text(fields, &["toolCallId", "tool_call_id"]).or_else(call_id),
        response_schema: schema.and_then(Value::as_object).cloned(),
        expires_at: text(&["expiresAt", "expires_at"]),
        metadata: metadata_of(fields),
        extra: JsonMap::new(),
    })
}

/// A text for the person in an old question.
fn message_of(value: &Value) -> Option<String> {
    let text = match value {
        Value::String(text) => text.as_str(),
        Value::Object(fields) => ["message", "prompt", "question", "data"]
            .iter()
            .filter_map(|name| fields.get(*name)?.as_str())
            .find(|text| !text.is_empty())?,
        _ => return None,
    };
    Some(text.to_owned()).filter(|text| !text.is_empty())
}

/// The old field `value` goes into the metadata.
fn metadata_of(fields: &JsonMap) -> Option<JsonMap> {
    let object = |value: Option<&Value>| value.and_then(Value::as_object).cloned();
    let mut metadata = object(fields.get("metadata")).unwrap_or_default();
    if let Some(value) = fields.get("value") {
        let mut own = object(metadata.get("agent_framework")).unwrap_or_default();
        own.entry("value").or_insert_with(|| value.clone());
        metadata.insert("agent_framework".to_owned(), own.into());
    }
    Some(metadata).filter(|metadata| !metadata.is_empty())
}

/// The end of a run that did not fail. The questions in `interrupts` go to the person.
#[must_use]
pub fn run_finished(run_id: &str, thread_id: &str, interrupts: &[JsonMap]) -> Event {
    let known: Vec<_> = interrupts.iter().filter_map(canonical_interrupt).collect();
    if known.is_empty() && !interrupts.is_empty() {
        tracing::warn!(
            "{} interrupt(s) present but none carried an id/interruptId; the run ends without them",
            interrupts.len()
        );
    }
    EventKind::RunFinished {
        thread_id: thread_id.to_owned(),
        run_id: run_id.to_owned(),
        result: None,
        outcome: (!known.is_empty()).then_some(Outcome::Interrupt { interrupts: known }),
    }
    .into()
}

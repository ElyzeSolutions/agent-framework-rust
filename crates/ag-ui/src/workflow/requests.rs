//! A question of a workflow, for a person.

use agent_framework_core::telemetry::log_text;
use agent_framework_core::types::{Content, ContentKind, JsonMap};
use agent_framework_workflows::{DataType, DataValue, RequestInfo};
use serde_json::{Value, json};

use crate::emit::{approval_interrupt, custom, is_hosted, is_recorded, own_arguments};
use crate::json::{result_text, written_object};
use crate::protocol::{Event, EventKind};

const CARD: &str = "WorkflowInterruptEvent";

/// A value as JSON. Without a JSON form the screen gets nothing in its place.
pub(super) fn json_of(value: &DataValue) -> Value {
    value.to_json().unwrap_or_else(|error| {
        tracing::warn!(kind = %value.data_type(), error = %log_text(&error), "a value of the workflow has no JSON form; the screen gets null");
        Value::Null
    })
}

/// What a person is asked, in the form of the protocol. `RUN_FINISHED` has it at the end of a run that waits.
///
/// An approval of a call has the form of all approvals. Every other question has a simple schema for its answer. A request
/// without an id gives nothing: nobody could answer it.
#[must_use]
pub fn workflow_interrupt(request: &RequestInfo) -> Option<JsonMap> {
    let payload = payload(request)?;
    let data = payload.get("data").cloned().unwrap_or_default();
    let value = match data {
        Value::Object(_) => data,
        other => json!({"data": other}),
    };
    let mut facts: JsonMap = payload
        .into_iter()
        .filter(|(_, it)| !it.is_null())
        .collect();
    facts.insert("value".to_owned(), value.clone());
    if let Some(interrupt) = approval(request, &facts) {
        return Some(interrupt);
    }
    facts.insert("type".to_owned(), "workflow_request_info".into());
    let mut interrupt = JsonMap::from_iter([
        ("id".to_owned(), request.request_id.as_str().into()),
        ("reason".to_owned(), "input_required".into()),
        ("value".to_owned(), value),
        ("metadata".to_owned(), json!({"agent_framework": facts})),
    ]);
    if let Some(schema) = schema(&request.response_type) {
        interrupt.insert("responseSchema".to_owned(), schema);
    }
    Some(interrupt)
}

/// The question whether a call may run.
fn approval(request: &RequestInfo, facts: &JsonMap) -> Option<JsonMap> {
    let content = asked_approval(request)?;
    let shown = content.shown_call()?;
    let call = shown.as_function_call()?;
    // The service checks its own arguments, and an agent runs only what is in its record. So nobody can change them here.
    let is_fixed = is_hosted(&shown) || is_recorded(&shown);
    let arguments = (!is_fixed).then(|| own_arguments(&content, &call.arguments_map()));
    let mut interrupt = approval_interrupt(&request.request_id, call, arguments.as_ref());
    let own = interrupt
        .get_mut("metadata")
        .and_then(|metadata| metadata.get_mut("agent_framework"))
        .and_then(Value::as_object_mut);
    if let Some(own) = own {
        own.extend(facts.clone());
    }
    Some(interrupt)
}

/// The approval request in a question, when it is one.
pub(super) fn asked_approval(request: &RequestInfo) -> Option<Content> {
    let is_content = matches!(request.data.data_type(), DataType::Named(name) if name == "content");
    let content = is_content.then(|| request.data.get::<Content>())??;
    content.as_approval_request().is_some().then_some(content)
}

/// What is asked, as a person must see it: without the value of the model for an argument that the program sets.
fn shown_data(request: &RequestInfo) -> Value {
    let shown = asked_approval(request).and_then(|mut content| {
        content.forced_arguments().next()?;
        let call = content.shown_call()?.into_owned();
        if let ContentKind::ApprovalRequest(request) = &mut content.kind {
            *request.function_call = call;
        }
        Some(json_of(&DataValue::new(content)))
    });
    shown.unwrap_or_else(|| json_of(&request.data))
}

/// The facts about a request that every screen gets.
fn payload(request: &RequestInfo) -> Option<JsonMap> {
    if request.request_id.is_empty() {
        return None;
    }
    let source = Some(request.source_executor_id.as_str()).filter(|id| !id.is_empty());
    Some(JsonMap::from_iter([
        ("request_id".to_owned(), request.request_id.as_str().into()),
        ("source_executor_id".to_owned(), source.into()),
        (
            "request_type".to_owned(),
            request.data.data_type().to_string().into(),
        ),
        (
            "response_type".to_owned(),
            request.response_type.to_string().into(),
        ),
        ("data".to_owned(), shown_data(request)),
    ]))
}

/// The question as events: a call of the tool `request_info`, and two events for a card.
pub(super) fn cards(request: &RequestInfo) -> Vec<Event> {
    let Some(payload) = payload(request) else {
        return Vec::new();
    };
    let id = request.request_id.clone();
    let mut events = vec![
        EventKind::ToolCallStart {
            tool_call_id: id.clone(),
            tool_call_name: "request_info".to_owned(),
            parent_message_id: None,
        }
        .into(),
        EventKind::ToolCallArgs {
            tool_call_id: id.clone(),
            delta: written_object(&payload),
        }
        .into(),
        EventKind::ToolCallEnd { tool_call_id: id }.into(),
    ];
    let card = payload.get("data").filter(|data| !data.is_null());
    let card = card.map(|data| custom(CARD, result_text(data)));
    events.push(custom("request_info", payload));
    events.extend(card);
    events
}

/// A simple schema for the answer. A screen can build a form from it.
fn schema(response: &DataType) -> Option<Value> {
    Some(match response {
        DataType::Any => json!({"description": "Resolved workflow response payload."}),
        DataType::Map(_) => json!({"type": "object", "additionalProperties": true}),
        DataType::List(item) => match schema(item) {
            Some(item) => json!({"type": "array", "items": item}),
            None => json!({"type": "array"}),
        },
        DataType::Named(name) => match name.as_ref() {
            "null" => return None,
            "string" | "boolean" | "integer" | "number" => json!({"type": name}),
            "message" | "content" => json!({"type": "object", "additionalProperties": true}),
            _ => described(response),
        },
        _ => described(response),
    })
}

fn described(response: &DataType) -> Value {
    json!({"description": format!("Resolved workflow response payload for {response}.")})
}

/// Adds the id of the checkpoint of this pause, so that another process can go on. An id that is there stays.
pub(super) fn add_checkpoint(interrupts: &mut [JsonMap], checkpoint_id: Option<&str>) {
    let Some(id) = checkpoint_id else {
        return;
    };
    for interrupt in interrupts {
        let metadata = interrupt.entry("metadata").or_insert_with(|| json!({}));
        let own = metadata.as_object_mut().map(|metadata| {
            metadata
                .entry("agent_framework")
                .or_insert_with(|| json!({}))
        });
        if let Some(Value::Object(own)) = own {
            own.entry("checkpoint_id").or_insert_with(|| id.into());
        }
    }
}

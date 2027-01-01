//! Unusual messages and options, compared with the results of the Python version.
//!
//! `python_requests.py` writes the cases and the results.

use agent_framework_core::types::{Content, Message, Raw, Role};
use agent_framework_core::{ChatOptions, ChatRequest, ToolChoice};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::requests::{client, list, map, open};

#[derive(Deserialize)]
struct Case {
    why: String,
    messages: Vec<Value>,
    options: Value,
    body: Option<Value>,
    error: Option<String>,
}

/// Cases with another result here, and the part of the body that is different.
fn differences() -> Vec<(&'static str, Value)> {
    let summary = json!([{"type": "summary_text", "text": "thinking"}]);
    vec![
        // Python loses the summary here. Its other function for the same content keeps it.
        (
            "a reasoning text and a summary",
            json!({"input": [{
                "type": "reasoning",
                "id": "rs_1",
                "summary": summary,
                "encrypted_content": "secret",
                "content": [{"type": "reasoning_text", "text": "long"}],
            }]}),
        ),
        // The field is a text at the service. Python sends a null.
        (
            "a question about a hosted tool without arguments",
            json!({"input": [{
                "type": "mcp_approval_request",
                "id": "ap_1",
                "arguments": "{}",
                "name": "f",
                "server_label": "docs",
            }]}),
        ),
        // The service refuses the strict mode for an object that is open on purpose, and nobody asked for that mode.
        (
            "a schema with other fields",
            json!({"text": {"format": {
                "type": "json_schema",
                "name": "A b!",
                "schema": {"type": "object", "additionalProperties": true},
                "strict": false,
            }}}),
        ),
        // The service finds the call of a result only by this id. Python sends the same one two times.
        (
            "two calls with the same id",
            json!({"input": [
                {"type": "function_call", "id": "fc_call_1", "call_id": "call_1", "name": "f", "arguments": "{}"},
                {"type": "function_call", "id": "fc_call_1-2", "call_id": "call_1-2", "name": "f", "arguments": "{}"},
                {"type": "function_call_output", "call_id": "call_1", "output": "ok"},
                {"type": "function_call_output", "call_id": "call_1-2", "output": "ok"},
            ]}),
        ),
    ]
}

fn message(json: &Value) -> Message {
    let content = |json: &Value| {
        let mut json = map(json.clone());
        let raw = json.remove("$raw").filter(|raw| !raw.is_null());
        let mut content = Content::from_json(json).unwrap();
        content.raw = raw.map_or_else(Raw::default, Raw::new);
        content
    };
    let role = Role::from(json["role"].as_str().unwrap().to_owned());
    let contents = list(&json["contents"]);
    Message::new(role, contents.iter().map(content).collect())
}

/// Reads JSON that is a text inside of the body, because the order of its keys can be different.
fn readable(value: &mut Value) {
    match value {
        Value::String(text) if text.starts_with('{') => {
            if let Ok(inner) = serde_json::from_str(text) {
                *value = inner;
            }
        }
        Value::Array(items) => items.iter_mut().for_each(readable),
        Value::Object(fields) => fields.values_mut().for_each(readable),
        _ => {}
    }
}

#[test]
fn makes_the_same_request_as_python() {
    let cases: Vec<Case> = serde_json::from_str(include_str!("python_requests.json")).unwrap();
    assert!(cases.len() > 130);
    let mut differences = differences();
    let mut wrong = Vec::new();
    for case in cases {
        let messages: Vec<_> = case.messages.iter().map(message).collect();
        let mut options: ChatOptions = open(case.options);
        if let Some(choice) = options.extra.remove("tool_choice") {
            options.tool_choice = ToolChoice::from_json(&choice).unwrap();
        }
        let request = ChatRequest::new(messages, options);
        let own = match client().prepare(&request) {
            Ok(body) => {
                let mut body = body.to_json().unwrap();
                // Python adds it when it sends the request.
                body.as_object_mut().unwrap().remove("stream");
                body
            }
            Err(error) => error.message().into(),
        };
        let mut expected = case.body.unwrap_or_else(|| case.error.unwrap().into());
        let place = differences.iter().position(|(why, _)| *why == case.why);
        if let Some(place) = place {
            let (_, fields) = differences.remove(place);
            expected.as_object_mut().unwrap().extend(map(fields));
        }
        let (mut left, mut right) = (own.clone(), expected.clone());
        readable(&mut left);
        readable(&mut right);
        if left != right {
            wrong.push(format!(
                "{}\n  here:   {own}\n  python: {expected}",
                case.why
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert!(differences.is_empty(), "{differences:?}");
}

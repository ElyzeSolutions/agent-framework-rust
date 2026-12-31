//! Reads items of the protocol as messages.

use std::collections::BTreeMap;

use agent_framework_core::Session;
use agent_framework_core::types::JsonMap;
use agent_framework_foundry_hosting_responses::testkit::{
    messages_of_history, messages_of_input, messages_with_questions,
};
use serde_json::{Value, json};

use super::{ask_in, content};

/// Where an item comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum From {
    Store,
    Caller,
}

/// True when the value has all fields of the other one with the same values. It can have more.
fn has(value: &Value, expected: &Value) -> bool {
    match (value, expected) {
        (Value::Object(value), Value::Object(expected)) => expected
            .iter()
            .all(|(key, field)| has(value.get(key).unwrap_or(&Value::Null), field)),
        (Value::Array(value), Value::Array(expected)) => {
            value.len() == expected.len()
                && value
                    .iter()
                    .zip(expected)
                    .all(|(one, other)| has(one, other))
        }
        (value, expected) => value == expected,
    }
}

fn maps(items: &[Value]) -> Vec<JsonMap> {
    let items = items.iter().cloned();
    items.map(super::map).collect()
}

/// The message of an item in its JSON form.
pub(crate) fn read(from: From, item: &Value) -> Value {
    let items = maps(std::slice::from_ref(item));
    let messages = match from {
        From::Store => messages_of_history(&items),
        From::Caller => messages_of_input(&items),
    };
    let mut messages = messages.unwrap();
    assert_eq!(messages.len(), 1);
    json!(messages.remove(0))
}

/// Checks the role and the contents of the message of an item.
#[track_caller]
pub(crate) fn assert_read(from: From, item: &Value, role: &str, contents: &Value) {
    assert_message(&read(from, item), role, contents);
}

/// Checks the role and the contents of a message in its JSON form.
#[track_caller]
pub(crate) fn assert_message(message: &Value, role: &str, contents: &Value) {
    assert_eq!(message["role"], role, "{message}");
    assert!(has(&message["contents"], contents), "{message}");
}

/// The error for an item, with its causes.
pub(crate) fn refusal(from: From, item: &Value) -> String {
    let items = maps(std::slice::from_ref(item));
    let messages = match from {
        From::Store => messages_of_history(&items),
        From::Caller => messages_of_input(&items),
    };
    messages.unwrap_err().message().to_owned()
}

/// The messages for items about a question with the id `apr-1`.
pub(crate) fn about_question(items: &[Value]) -> Vec<Value> {
    let question = content(json!({
        "type": "function_approval_request",
        "id": "apr-1",
        "function_call": {
            "type": "function_call", "call_id": "call_1", "name": "delete_file",
            "arguments": "{\"path\": \"/foo\"}", "hosted": true, "server_name": "my_server",
        },
    }));
    let session = Session::new();
    ask_in(&session, &[question]);
    let ids = BTreeMap::from([("apr-1".to_owned(), "apr-1".to_owned())]);
    let messages = messages_with_questions(&maps(items), &session, &ids).unwrap();
    messages.iter().map(|message| json!(message)).collect()
}

/// The id of a question at the agent on each call of an MCP server.
pub(crate) fn questions_of_calls(items: &[Value], ids: &[(&str, &str)]) -> Vec<Value> {
    let ids = ids.iter();
    let ids = ids
        .map(|(wire, native)| ((*wire).to_owned(), (*native).to_owned()))
        .collect();
    let messages = messages_with_questions(&maps(items), &Session::new(), &ids).unwrap();
    let contents = messages.iter().flat_map(|message| &message.contents);
    let id = |content: &agent_framework_core::types::Content| {
        let id = content.additional_properties.get("approval_request_id");
        id.cloned().unwrap_or_default()
    };
    contents.map(id).collect()
}

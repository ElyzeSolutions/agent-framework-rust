//! The conversation of a request with calls, and requests with a mistake.

use agent_framework_core::types::JsonMap;
use agent_framework_hosting_openai::AllowedOptions;
use agent_framework_hosting_openai::chat_completions::{
    chat_completions_to_run, messages_from_chat_completions,
};
use serde_json::{Value, json};

/// Role, kind of the content, id of the call and text or result.
fn shown(messages: &Value) -> Vec<(String, String, String, String)> {
    let messages = messages_from_chat_completions(messages).unwrap();
    let mut all = Vec::new();
    for message in &messages {
        for content in &message.contents {
            let json = content.to_json();
            let text = |key: &str| {
                let value = json.get(key).cloned().unwrap_or_default();
                value.as_str().unwrap_or_default().to_owned()
            };
            let said = [text("text"), text("result"), text("arguments")].concat();
            let role = message.role.as_str().to_owned();
            all.push((role, text("type"), text("call_id"), said));
        }
    }
    all
}

fn row(role: &str, kind: &str, id: &str, text: &str) -> (String, String, String, String) {
    (role.into(), kind.into(), id.into(), text.into())
}

#[test]
fn calls_and_their_results_come_along() {
    let read = shown(&json!([
        {"role": "assistant", "content": null, "tool_calls": [
            {"id": "a", "type": "function", "function": {"name": "f", "arguments": "{}"}},
            {"id": "b", "type": "custom", "custom": {"name": "g", "input": "x"}},
        ]},
        {"role": "tool", "tool_call_id": "a", "content": "one"},
        {"role": "tool", "tool_call_id": "b", "content": [
            {"type": "text", "text": "t"}, {"type": "text", "text": "wo"},
        ]},
    ]));
    let expected = [
        row("assistant", "function_call", "a", "{}"),
        row("assistant", "function_call", "b", "x"),
        row("tool", "function_result", "a", "one"),
        row("tool", "function_result", "b", "two"),
    ];
    assert_eq!(read, expected);
}

#[test]
fn a_call_in_the_oldest_form_finds_its_result() {
    let call = json!({"role": "assistant", "function_call": {"name": "f", "arguments": "{}"}});
    let result = json!({"role": "function", "name": "f", "content": "ok"});
    let read = shown(&json!([call, result, call, result]));
    let ids: Vec<_> = read.iter().map(|row| row.2.as_str()).collect();
    assert_eq!(ids, ["call_1", "call_1", "call_2", "call_2"]);
}

#[test]
fn a_refusal_of_the_model_stays_one() {
    let refusal = json!([{"role": "assistant", "content": null, "refusal": "No."}]);
    let read = messages_from_chat_completions(&refusal).unwrap();
    assert!(read[0].contents[0].is_refusal());
}

#[test]
fn a_mistake_in_a_message_is_for_the_caller() {
    for messages in [
        json!(null),
        json!([]),
        json!("Hi"),
        json!([17]),
        json!([{"role": "admin", "content": "Hi"}]),
        json!([{"content": "Hi"}]),
        json!([{"role": "user"}]),
        json!([{"role": "tool", "content": "no id"}]),
        json!([{"role": "assistant", "tool_calls": {}}]),
        json!([{"role": "assistant", "tool_calls": [{"id": "a"}]}]),
        json!([{"role": "user", "content": [{"type": "video"}]}]),
        json!([{"role": "user", "content": [{"type": "text"}]}]),
        json!([{"role": "user", "content": [{"type": "image_url", "image_url": {"url": "data:image/png;base64,%"}}]}]),
        json!([{"role": "user", "content": [{"type": "input_audio", "input_audio": {"data": "AQI="}}]}]),
        json!([{"role": "user", "content": [{"type": "file", "file": {}}]}]),
    ] {
        let mut body = JsonMap::new();
        body.insert("messages".to_owned(), messages.clone());
        let error = chat_completions_to_run(&body, &AllowedOptions::all()).unwrap_err();
        assert_eq!(error.status, 400, "{messages}");
        assert_eq!(error.param.as_deref(), Some("messages"), "{messages}");
    }
}

#[test]
fn one_request_has_one_answer() {
    let mut body = JsonMap::new();
    body.insert(
        "messages".to_owned(),
        json!([{"role": "user", "content": "Hi"}]),
    );
    for (count, is_good) in [(json!(1), true), (Value::Null, true), (json!(2), false)] {
        body.insert("n".to_owned(), count);
        let run = chat_completions_to_run(&body, &AllowedOptions::all());
        assert_eq!(run.is_ok(), is_good);
    }
}

#[test]
fn the_new_name_of_the_limit_wins() {
    let body = json!({
        "messages": [{"role": "user", "content": "Hi"}],
        "max_tokens": 5,
        "max_completion_tokens": 7,
    });
    let body: JsonMap = serde_json::from_value(body).unwrap();
    let run = chat_completions_to_run(&body, &AllowedOptions::default()).unwrap();
    assert_eq!(run.options.max_tokens, Some(7));
}

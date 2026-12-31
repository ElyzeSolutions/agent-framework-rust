use agent_framework_core::ChatOptions;
use agent_framework_core::types::{Content, Message};
use serde_json::{Value, json};

use crate::service::{Server, answer, ask, assistant, messages};

#[test]
fn test_parse_duplicate_tool_names_get_unique_call_ids() {
    let call = |query: &str| json!({"function": {"name": "search", "arguments": {"query": query}}});
    let calls = json!({"tool_calls": [call("Azure"), call("AWS")]});
    let answer = ask(
        &Server::whole(answer(calls, json!({}))),
        ChatOptions::default(),
    )
    .unwrap();
    let calls = answer.messages[0].contents.iter();
    let ids: Vec<_> = calls
        .map(|call| &call.as_function_call().unwrap().call_id)
        .collect();
    assert_eq!(ids.len(), 2);
    assert_ne!(ids[0], ids[1]);
    for id in ids {
        uuid::Uuid::parse_str(id).unwrap();
    }
}

fn call(id: &str, name: &str) -> Content {
    Content::function_call(id, name, "{}")
}

fn result(id: &str, text: &str) -> Content {
    Content::function_result(id, text)
}

/// The text and the name of each result.
fn results(messages: &[Value]) -> Vec<(&str, &str)> {
    let results = messages.iter().filter(|message| message["role"] == "tool");
    results
        .map(|it| {
            (
                it["content"].as_str().unwrap(),
                it["tool_name"].as_str().unwrap(),
            )
        })
        .collect()
}

/// The name goes to the server as it is, also with a colon.
#[test]
fn test_format_tool_message_strips_unique_suffix() {
    let sent = messages(vec![
        assistant(vec![call("c1", "search:advanced")]),
        Message::tool(vec![result("c1", "found it")]),
    ]);
    assert_eq!(results(&sent), [("found it", "search:advanced")]);
}

#[test]
fn test_mixed_policy_approval_roles_preserve_tool_result() {
    let request = Content::approval_request("guarded", call("guarded", "sink"));
    let sent = messages(vec![
        Message::tool(vec![result("safe", "safe result")]),
        assistant(vec![request]),
    ]);
    let roles: Vec<_> = sent.iter().map(|message| &message["role"]).collect();
    assert_eq!(roles, ["tool", "assistant"]);
    assert_eq!(sent[0]["content"], "safe result");
}

#[test]
fn test_tool_message_gets_name_from_matching_function_call() {
    let sent = messages(vec![
        Message::user("weather in Paris and Oslo?"),
        assistant(vec![call("c1", "get_weather"), call("c2", "get_time")]),
        Message::tool(vec![result("c2", "10:00"), result("c1", "sunny")]),
    ]);
    assert_eq!(
        results(&sent),
        [("10:00", "get_time"), ("sunny", "get_weather")]
    );
}

#[test]
fn test_tool_message_name_with_reused_call_id() {
    let sent = messages(vec![
        Message::user("weather?"),
        assistant(vec![call("c1", "get_weather")]),
        Message::tool(vec![result("c1", "sunny")]),
        Message::user("time?"),
        assistant(vec![call("c1", "get_time")]),
        Message::tool(vec![result("c1", "10:00")]),
    ]);
    assert_eq!(
        results(&sent),
        [("sunny", "get_weather"), ("10:00", "get_time")]
    );
}

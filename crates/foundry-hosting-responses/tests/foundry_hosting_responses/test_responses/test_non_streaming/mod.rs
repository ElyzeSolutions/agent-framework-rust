//! Answers in one body.

mod computers;
mod history;
mod sources;
pub(in crate::test_responses) mod tools;

use agent_framework_core::types::Message;
use http::StatusCode;
use serde_json::json;

use crate::support::cites::assistant;
use crate::support::{Caller, agent, call, content, host, messages, parse_with, says, text, types};
use agent_framework_core::types::Content;

#[tokio::test]
async fn test_basic_text_response() {
    let reply = Caller::local(host(&says("Hello!"))).say("Hi", false).await;
    let kind = reply.headers["content-type"].to_str().unwrap();
    assert!(kind.contains("application/json"));
    assert_eq!(reply.complete()["object"], "response");
    assert_eq!(types(&reply.output()), ["message"]);
    assert_eq!(reply.text(), "Hello!");
}

#[tokio::test]
async fn test_function_call_and_result() {
    let agent = agent(messages(vec![
        assistant(vec![call("call_1", "get_weather", json!({"loc": "NYC"}))]),
        Message::tool(vec![Content::function_result("call_1", "sunny")]),
        Message::assistant("The weather is sunny!"),
    ]));
    let reply = Caller::local(host(&agent)).say("Hello", false).await;
    let expected = ["function_call", "function_call_output", "message"];
    assert_eq!(types(&reply.output()), expected);
}

#[tokio::test]
async fn test_reasoning_content() {
    let id = "rs_576d207b35d96b3200pkcXkMwXAij920Wcv7WhRXiMPiLdOA63";
    let agent = agent(messages(vec![assistant(vec![
        content(json!({
            "type": "text_reasoning", "id": id, "text": "Let me ", "protected_data": "encrypted-reasoning",
        })),
        content(json!({"type": "text_reasoning", "id": id, "text": "think..."})),
        text("The answer is 42"),
    ])]));
    let reply = Caller::local(host(&agent)).say("Hello", false).await;
    assert_eq!(types(&reply.output()), ["reasoning", "message"]);
    let reasoning = &reply.output()[0];
    assert_eq!(reasoning["id"], id);
    assert_eq!(reasoning["encrypted_content"], "encrypted-reasoning");
    let parts = reasoning["summary"].as_array().unwrap();
    assert_eq!(parts.len(), 1);
    assert_eq!(parts[0]["text"], "Let me think...");
}

#[tokio::test]
async fn test_empty_response() {
    let reply = Caller::local(host(&agent(messages(vec![]))))
        .say("Hello", false)
        .await;
    assert!(reply.output().is_empty());
}

#[tokio::test]
async fn test_parse_input_options_forwarded() {
    let agent = says("ok");
    let caller = Caller::local(parse_with(host(&agent), super::settings));
    let more = json!({
        "temperature": 0.5, "top_p": 0.9, "max_output_tokens": 1024, "parallel_tool_calls": false,
    });
    let reply = caller.say_with("Hello", false, more).await;
    assert_eq!(reply.status, StatusCode::OK);
    super::assert_settings(&agent, false);
}

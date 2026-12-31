use agent_framework_core::ChatOptions;
use agent_framework_core::telemetry::FreshProcess;
use agent_framework_core::types::{
    Arguments, ChatResponse, Content, FinishReason, JsonMap, Role, UsageDetails,
};
use serde_json::{Value, json};

use crate::service::{Server, answer, ask, call, say, with};

fn read(answer: Value) -> ChatResponse {
    ask(&Server::whole(answer), ChatOptions::default()).unwrap()
}

fn contents(message: Value) -> Vec<Content> {
    read(answer(message, "stop")).messages[0].contents.clone()
}

fn map(value: Value) -> JsonMap {
    value.as_object().unwrap().clone()
}

#[test]
fn test_get_response_marks_feature_used() {
    let process = FreshProcess::start();
    ask(&Server::whole(say("ok")), ChatOptions::default()).unwrap();
    assert_eq!(process.token().as_deref(), Some("v1.1000000000000000"));
}

#[test]
fn test_get_response_basic() {
    let server = Server::whole(say("hello"));
    let answer = ask(&server, ChatOptions::default()).unwrap();
    assert_eq!(answer.text(), "hello");
    assert_eq!(answer.finish_reason, Some(FinishReason::STOP));
    let usage = UsageDetails::new().with(UsageDetails::INPUT, 5);
    let usage = usage
        .with(UsageDetails::OUTPUT, 7)
        .with(UsageDetails::TOTAL, 12);
    assert_eq!(answer.usage_details, Some(usage));
    let body = &server.bodies()[0];
    assert_eq!(body["model"], "mistral-small-latest");
    assert_eq!(body["messages"], json!([{"role": "user", "content": "hi"}]));
}

/// The answer with these fields beside the usual counts.
fn counted(more: Value) -> ChatResponse {
    let mut usage = json!({"prompt_tokens": 100, "completion_tokens": 7, "total_tokens": 107});
    usage.as_object_mut().unwrap().extend(map(more));
    read(with(say("hello"), "usage", usage))
}

#[test]
fn test_get_response_includes_cached_input_tokens() {
    let answer = counted(json!({"prompt_tokens_details": {"cached_tokens": 80}}));
    let usage = answer.usage_details.unwrap();
    assert_eq!(usage.get(UsageDetails::CACHE_READ), Some(80));
}

#[test]
fn test_get_response_includes_extended_usage() {
    let answer = counted(json!({
        "prompt_audio_seconds": 4,
        "prompt_tokens_details": {"audio_tokens": 12},
        "service_tier": "priority",
    }));
    let usage = answer.usage_details.unwrap();
    assert_eq!(usage.get("mistral.prompt_audio_seconds"), Some(4));
    assert_eq!(usage.get("mistral.prompt_audio_tokens"), Some(12));
    assert_eq!(answer.additional_properties["service_tier"], "priority");
    let own = &answer.additional_properties["mistral"];
    assert_eq!(own["service_tier"], "priority");
}

#[test]
fn test_get_response_ignores_invalid_cached_input_tokens() {
    for wrong in [json!("80"), json!(80.5), json!(true), json!(false)] {
        let answer = counted(json!({"prompt_tokens_details": {"cached_tokens": wrong}}));
        let usage = answer.usage_details.unwrap();
        assert_eq!(usage.get("prompt/cached_tokens"), None);
        assert_eq!(usage.get(UsageDetails::CACHE_READ), None);
    }
}

#[test]
fn test_parse_tool_calls() {
    let arguments = json!(r#"{"location": "Paris"}"#);
    let call = call("get_weather", arguments, Some("abc123XYZ"), None);
    let answer = read(answer(json!({"tool_calls": [call]}), "tool_calls"));
    assert_eq!(answer.finish_reason, Some(FinishReason::TOOL_CALLS));
    assert_eq!(answer.messages[0].contents.len(), 1);
    let call = answer.messages[0].contents[0].as_function_call().unwrap();
    assert_eq!(call.call_id, "abc123XYZ");
    assert_eq!(call.name, "get_weather");
    assert_eq!(call.arguments_map(), map(json!({"location": "Paris"})));
}

#[test]
fn test_parse_empty_choices_returns_empty_assistant_message() {
    let answer = read(with(say(""), "choices", json!([])));
    assert_eq!(answer.messages.len(), 1);
    assert_eq!(answer.messages[0].role, Role::ASSISTANT);
    assert_eq!(answer.messages[0].contents.len(), 0);
}

#[test]
fn test_parse_thinking_chunks() {
    let content = json!([
        {"type": "thinking", "thinking": [{"type": "text", "text": "reasoning..."}]},
        {"type": "text", "text": "answer"},
    ]);
    let answer = read(answer(json!({"content": content}), "stop"));
    let reasoning = answer.messages[0].contents[0].as_reasoning().unwrap();
    assert_eq!(reasoning.text.as_deref(), Some("reasoning..."));
    assert_eq!(answer.text(), "answer");
}

#[test]
fn test_response_content_edge_cases() {
    let thinking = |parts: Value| json!([{"type": "thinking", "thinking": parts}]);
    let found = contents(json!({
        "content": thinking(json!([{"type": "text", "text": "reasoning"}])),
        "tool_calls": [call("mapping", json!({"value": 1}), Some("abc123XYZ"), None)],
    }));
    let reasoning = found[0].as_reasoning().unwrap();
    assert_eq!(reasoning.text.as_deref(), Some("reasoning"));
    let call = found[1].as_function_call().unwrap();
    assert_eq!(
        call.arguments,
        Some(Arguments::Map(map(json!({"value": 1}))))
    );

    let answer = read(with(say("x"), "created", json!("invalid")));
    assert_eq!(answer.created_at, None);
    assert_eq!(contents(json!({"content": thinking(json!([]))})).len(), 0);
}

fn reason(reason: Value) -> Option<FinishReason> {
    let choice = json!({"index": 0, "finish_reason": reason, "message": {"content": "x"}});
    read(with(say("x"), "choices", json!([choice]))).finish_reason
}

#[test]
fn test_parse_finish_reason_model_length() {
    assert_eq!(reason(json!("model_length")), Some(FinishReason::LENGTH));
}

#[test]
fn test_parse_finish_reason_unmapped_is_preserved() {
    assert_eq!(reason(json!("error")), Some("error".into()));
}

#[test]
fn test_parse_finish_reason_null() {
    assert_eq!(reason(Value::Null), None);
}

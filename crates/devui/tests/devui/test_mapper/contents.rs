//! The events of an agent.

use agent_framework_core::types::{
    AgentResponse, Content, ContentKind, Message, ReasoningContent, UsageDetails,
};
use agent_framework_devui::map::Mapper;
use agent_framework_testkit::Logs;
use serde_json::{Value, json};

use super::{mapper, output_text, refusal, update};
use crate::helpers::fields;
use crate::site::{of_type, types};

const TEXT: &str = "response.output_text.delta";
const ITEM: &str = "response.output_item.added";
const ARGUMENTS: &str = "response.function_call_arguments.delta";
const RESULT: &str = "response.function_result.complete";
const REASONING: &str = "response.reasoning_text.delta";

fn reasoning(text: Option<&str>) -> Content {
    Content::new(ContentKind::Reasoning(ReasoningContent {
        text: text.map(str::to_owned),
        ..ReasoningContent::default()
    }))
}

fn call(arguments: impl Into<agent_framework_core::types::Arguments>) -> Content {
    Content::function_call("call_123", "get_weather", arguments)
}

/// All parts of this kind, joined.
fn deltas(events: &[Value], kind: &str) -> String {
    let events = of_type(events, kind).into_iter();
    events
        .map(|event| event["delta"].as_str().unwrap())
        .collect()
}

#[test]
fn test_critical_isinstance_bug_detection() {
    let events = update(&mut mapper(), vec![Content::text("Bug detection test")]);
    assert_eq!(deltas(&events, TEXT), "Bug detection test");
}

#[test]
fn test_text_content_mapping() {
    let events = update(&mut mapper(), vec![Content::text("Hello, clean test!")]);
    assert_eq!(types(&events), [ITEM, "response.content_part.added", TEXT]);
    assert_eq!(events[0]["item"]["type"], "message");
    assert_eq!(events[0]["item"]["role"], "assistant");
    assert_eq!(events[1]["part"]["type"], "output_text");
    assert_eq!(events[2]["delta"], "Hello, clean test!");
}

#[test]
fn test_reasoning_content_mapping_handles_missing_text() {
    let cases = [
        (None, ""),
        (Some(""), ""),
        (Some("Thinking..."), "Thinking..."),
    ];
    for (text, delta) in cases {
        let logs = Logs::start();
        let contents = vec![reasoning(text), Content::text("Final answer.")];
        let events = update(&mut mapper(), contents);
        assert_eq!(of_type(&events, "error").len(), 0);
        let thoughts = of_type(&events, REASONING);
        assert_eq!(thoughts.len(), 1);
        assert_eq!(thoughts[0]["delta"], delta);
        assert_eq!(deltas(&events, TEXT), "Final answer.");
        assert_eq!(logs.warnings(), [""; 0]);
    }
}

#[test]
fn test_marked_refusal_text_mapping() {
    let content = Content::text("I cannot help.")
        .with_property("core", json!({ "model_output_kind": "refusal" }));
    let events = update(&mut mapper(), vec![content]);
    let kinds = [
        ITEM,
        "response.content_part.added",
        "response.refusal.delta",
    ];
    assert_eq!(types(&events), kinds);
    assert_eq!(events[1]["part"]["type"], "refusal");
    assert_eq!(events[2]["delta"], "I cannot help.");
}

#[test]
fn test_marked_refusal_text_aggregation() {
    let mut mapper = mapper();
    update(&mut mapper, vec![refusal("I cannot help.")]);
    let response = mapper.response();
    assert_eq!(response["output"].as_array().unwrap().len(), 1);
    let content = json!([{ "type": "refusal", "refusal": "I cannot help." }]);
    assert_eq!(response["output"][0]["content"], content);
}

#[test]
fn test_mixed_text_and_refusal_keep_separate_content_indexes() {
    let mut mapper = mapper();
    let contents = vec![
        Content::text("Partial answer."),
        refusal("I cannot continue."),
    ];
    let events = update(&mut mapper, contents);
    let parts = of_type(&events, "response.content_part.added");
    let read = |event: &&Value| {
        (
            event["content_index"].clone(),
            event["part"]["type"].clone(),
        )
    };
    let parts: Vec<_> = parts.iter().map(read).collect();
    assert_eq!(
        parts,
        [
            (json!(0), json!("output_text")),
            (json!(1), json!("refusal"))
        ]
    );
    let response = mapper.response();
    assert_eq!(response["output"].as_array().unwrap().len(), 1);
    let content = &response["output"][0]["content"];
    assert_eq!(content[0]["text"], "Partial answer.");
    assert_eq!(content[1]["refusal"], "I cannot continue.");
}

#[test]
fn test_function_call_mapping() {
    let events = update(
        &mut mapper(),
        vec![call(fields(json!({ "location": "TestCity" })))],
    );
    assert_eq!(types(&events), [ITEM, ARGUMENTS]);
    assert!(deltas(&events, ARGUMENTS).contains("TestCity"));
}

#[test]
fn test_streaming_function_call_mapping_adds_item_once() {
    let mut mapper = mapper();
    let mut events = update(&mut mapper, vec![call(r#"{"location":"#)]);
    events.extend(update(&mut mapper, vec![call(r#""Seattle"}"#)]));
    assert_eq!(of_type(&events, ITEM).len(), 1);
    assert_eq!(deltas(&events, ARGUMENTS), r#"{"location":"Seattle"}"#);
}

fn one_result(content: Content) -> Value {
    let events = update(&mut mapper(), vec![content]);
    let results = of_type(&events, RESULT);
    assert_eq!(results.len(), 1);
    results[0].clone()
}

#[test]
fn test_function_result_content_with_string_result() {
    let result = one_result(Content::function_result("test_call_123", "Hello, World!"));
    assert_eq!(result["output"], "Hello, World!");
    assert_eq!(result["call_id"], "test_call_123");
    assert_eq!(result["status"], "completed");
}

#[test]
fn test_function_result_content_with_nested_content_objects() {
    let items = vec![Content::text("Hello from MCP!")];
    let result = one_result(Content::function_result("mcp_call_456", items));
    assert!(
        result["output"]
            .as_str()
            .unwrap()
            .contains("Hello from MCP!")
    );
    assert_eq!(result["call_id"], "mcp_call_456");
}

#[test]
fn test_error_content_mapping() {
    let mut content = Content::error("Test error");
    content.as_error_mut().unwrap().error_code = Some("test_code".to_owned());
    let events = update(&mut mapper(), vec![content]);
    assert_eq!(types(&events), ["error"]);
    assert_eq!(events[0]["message"], "Test error");
    assert_eq!(events[0]["code"], "test_code");
}

#[test]
fn test_mixed_content_types() {
    let contents = vec![
        Content::text("Starting..."),
        call(fields(json!({ "data": "test" }))),
        Content::text("Done!"),
    ];
    let events = update(&mut mapper(), contents);
    assert_eq!(deltas(&events, TEXT), "Starting...Done!");
    assert_eq!(deltas(&events, ARGUMENTS), r#"{"data":"test"}"#);
}

fn usage(counts: [i64; 6]) -> Content {
    let names = [
        UsageDetails::INPUT,
        UsageDetails::OUTPUT,
        UsageDetails::TOTAL,
        UsageDetails::CACHE_CREATION,
        UsageDetails::CACHE_READ,
        UsageDetails::REASONING,
    ];
    let mut usage = UsageDetails::new();
    for (name, count) in names.into_iter().zip(counts) {
        usage.set(name, count);
    }
    Content::usage(usage)
}

#[test]
fn test_usage_content_preserves_token_details() {
    let mut mapper = mapper();
    assert_eq!(
        update(&mut mapper, vec![usage([10, 5, 15, 3, 4, 2])]),
        Vec::<Value>::new()
    );
    assert_eq!(
        update(&mut mapper, vec![usage([4, 3, 7, 1, 2, 1])]),
        Vec::<Value>::new()
    );
    let expected = json!({
        "input_tokens": 14,
        "output_tokens": 8,
        "total_tokens": 22,
        "input_tokens_details": { "cached_tokens": 6, "cache_write_tokens": 4 },
        "output_tokens_details": { "reasoning_tokens": 3 },
    });
    assert_eq!(mapper.response()["usage"], expected);
}

#[test]
fn test_zero_usage_content_does_not_use_estimate() {
    let mut mapper = mapper();
    assert_eq!(
        update(&mut mapper, vec![usage([0; 6])]),
        Vec::<Value>::new()
    );
    let usage = &mapper.response()["usage"];
    for name in ["input_tokens", "output_tokens", "total_tokens"] {
        assert_eq!(usage[name], 0, "{name}");
    }
}

#[test]
fn test_missing_usage_is_not_estimated() {
    assert_eq!(mapper().response()["usage"], Value::Null);
}

#[test]
fn test_agent_run_response_mapping() {
    let text = "Complete response from run()";
    let mut mapper = mapper();
    let events = mapper.answer(&AgentResponse::new(vec![Message::assistant(text)]));
    assert_eq!(deltas(&events, TEXT), text);
    assert_eq!(output_text(&mapper.response()), text);
}

#[test]
fn test_unknown_content_fallback() {
    let json = json!({ "type": "weird_unknown_content" });
    let content = Content::from_json(json.as_object().unwrap().clone()).unwrap();
    let events = update(&mut mapper(), vec![content]);
    assert_eq!(types(&events), [TEXT]);
    let delta = events[0]["delta"].as_str().unwrap();
    assert!(delta.contains("Unknown content type"), "{delta}");
    assert!(delta.contains("weird_unknown_content"), "{delta}");
}

fn thought(text: Option<&str>) -> Value {
    let events = Mapper::new(None, None).update(&agent_framework_testkit::agent_update(
        None,
        vec![reasoning(text)],
    ));
    assert_eq!(types(&events), [REASONING]);
    events[0]["delta"].clone()
}

#[test]
fn test_map_reasoning_content_with_none_text() {
    assert_eq!(thought(None), "");
}

#[test]
fn test_map_reasoning_content_with_valid_text() {
    let text = "Thinking through the steps...";
    assert_eq!(thought(Some(text)), text);
}

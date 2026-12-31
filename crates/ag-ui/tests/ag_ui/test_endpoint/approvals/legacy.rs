//! Old screens answer a question with the result of a tool.

use agent_framework_testkit::{FakeClient, Logs};

use super::*;

const YES: &str = "{\"accepted\":true}";

/// A message with this call.
fn wants(id: &str, name: &str, arguments: &str) -> Value {
    let function = json!({"name": name, "arguments": arguments});
    json!({"role": "assistant", "toolCalls": [{"id": id, "type": "function", "function": function}]})
}

fn result(id: &str, content: &str) -> Value {
    json!({"role": "tool", "toolCallId": id, "content": content})
}

/// An agent that has asked these questions, and the events of the messages that come then.
async fn answered(
    tools: &[&str],
    arguments: &[&str],
    questions: &[(&str, &str, &str, &str)],
    messages: &Value,
) -> (Value, Vec<String>) {
    let ran = Ran::new();
    let tools = tools.iter().map(|name| ran.free(name, arguments, ""));
    let tools: Vec<_> = tools.collect();
    let agent = screen(&FakeClient::new([says("Done.")]), tools);
    for question in questions {
        asked(&agent, "thread-legacy", *question);
    }
    let talk = Talk::new(agent, "thread-legacy");
    let events = talk.send(&json!({"messages": messages})).await;
    (events, ran.all())
}

#[tokio::test]
async fn test_endpoint_agent_legacy_tool_message_uses_unique_pending_call_id() {
    let ran = Ran::new();
    let seattle = json!({"city": "Seattle"});
    let call = call_with_id(
        "af-call-weather",
        "get_weather",
        "provider-weather",
        seattle,
    );
    let client = FakeClient::new([reply(&[json!([call])]), says("Done.")]);
    let agent = screen(&client, weather_tool(&ran));
    let talk = Talk::new(agent, "thread-legacy-message");
    talk.ask("Weather?").await;

    let logs = Logs::start();
    let messages = json!([
        wants("provider-weather", "get_weather", "{\"city\":\"Seattle\"}"),
        result("provider-weather", YES),
    ]);
    let events = talk.send(&json!({"messages": messages})).await;
    assert_eq!(ran.all(), ["get_weather:Seattle"], "{events}");
    let expected = "Translated a legacy AG-UI tool-message approval";
    assert!(logs.warnings().iter().any(|line| line.contains(expected)));
}

#[tokio::test]
async fn test_endpoint_agent_legacy_tool_message_reuses_historical_confirm_changes_call_id() {
    let current = r#"{"value":"current"}"#;
    let id = "provider-reused";
    let messages = json!([
        wants(id, "confirm_changes", "{}"),
        result(id, YES),
        wants(id, "guarded_tool", current),
        result(id, YES),
    ]);
    let question = ("af-call-current", id, "guarded_tool", current);
    let (events, ran) = answered(&["guarded_tool"], &["value"], &[question], &messages).await;
    assert_eq!(ran, ["guarded_tool:current"], "{events}");
    no_error(&events);
}

#[tokio::test]
async fn test_endpoint_agent_legacy_tool_message_rejects_reused_call_id() {
    let id = "provider-reused";
    let messages = json!([wants(id, "first_tool", "{}"), result(id, YES)]);
    let questions = [
        ("approval-first", id, "first_tool", "{}"),
        ("approval-second", id, "second_tool", "{}"),
    ];
    let (events, ran) = answered(&["first_tool", "second_tool"], &[], &questions, &messages).await;
    assert_eq!(ran, [""; 0]);
    let end = last(&events);
    assert_eq!(end["type"], "RUN_ERROR");
    let expected = "does not identify exactly one retained pending local occurrence";
    assert!(has(&end["message"], expected), "{end}");
}

#[tokio::test]
async fn test_endpoint_agent_legacy_tool_message_cannot_collide_with_interrupt_id() {
    let id = "af-call-secret";
    let result = json!({"role": "tool", "actionExecutionId": id, "content": null, "result": {"accepted": true}});
    let messages = json!([wants(id, "guarded_tool", "{}"), result]);
    let question = (id, "provider-real", "guarded_tool", "{}");
    let (events, ran) = answered(&["guarded_tool"], &[], &[question], &messages).await;
    assert_eq!(ran, [""; 0]);
    assert_eq!(last(&events)["code"], "APPROVAL_RESUME_REQUIRED");
}

#[tokio::test]
async fn test_endpoint_agent_legacy_tool_message_rejects_duplicate_decisions() {
    let id = "provider-call";
    let messages = json!([
        wants(id, "guarded_tool", "{}"),
        result(id, YES),
        result(id, "{\"accepted\":false}"),
    ]);
    let question = ("af-call-current", id, "guarded_tool", "{}");
    let (events, ran) = answered(&["guarded_tool"], &[], &[question], &messages).await;
    assert_eq!(ran, [""; 0]);
    let end = last(&events);
    assert_eq!(end["code"], "APPROVAL_RESUME_INVALID");
    assert!(has(&end["message"], "repeats call_id"), "{end}");
}

#[tokio::test]
async fn test_endpoint_agent_historical_legacy_approval_cannot_authorize_newer_reused_call() {
    let id = "provider-reused";
    let messages = json!([
        wants(id, "old_tool", "{\"value\":\"old\"}"),
        result(id, YES),
        {"role": "user", "content": "Continue without approving anything."},
    ]);
    let question = (
        "af-call-current",
        id,
        "dangerous_tool",
        "{\"value\":\"new\"}",
    );
    let (events, ran) = answered(&["dangerous_tool"], &["value"], &[question], &messages).await;
    assert_eq!(ran, [""; 0]);
    assert_eq!(last(&events)["code"], "APPROVAL_RESUME_REQUIRED");
}

//! `post_model_call`: the answer of the model.

use agent_framework_agent::ChatAgent;
use agent_framework_agent_hooks::sdk::Interceptor;
use agent_framework_core::AgentExt;
use agent_framework_core::types::{
    AgentResponse, ChatResponse, Content, FinishReason, FunctionCall, Message, Raw, Role,
    UsageDetails,
};
use agent_framework_testkit::{FakeClient, say};
use serde_json::{Value, json};

use super::{NO_OBJECT, brief, message};
use crate::guards::{Allow, change};
use crate::runs::{agent, hooks, play};

/// The answer after the hook saw it. Nothing runs the calls, so they are in the answer.
async fn after(
    response: ChatResponse,
    guard: impl Interceptor + 'static,
) -> Result<AgentResponse, String> {
    let agent = ChatAgent::builder(FakeClient::new([response]));
    let agent = agent.tool_loop(|config| config.is_enabled = false);
    let agent = agent.middleware(hooks(guard)).build().unwrap();
    let end = play(agent.run("hi"), false).await.end;
    end.map_err(|error| error.message().to_owned())
}

async fn changed(response: ChatResponse, path: &'static str, value: Value) -> AgentResponse {
    let guard = change("post_model_call", path, value);
    after(response, guard).await.unwrap()
}

async fn refused(response: ChatResponse, path: &'static str, value: Value) -> String {
    let guard = change("post_model_call", path, value);
    after(response, guard).await.unwrap_err()
}

fn said(id: &str, contents: Vec<Content>) -> Message {
    message(Role::ASSISTANT, id, contents)
}

fn call(id: &str, arguments: &str) -> Content {
    FunctionCall::new(id, "forecast", arguments).into()
}

/// The id, the name and the arguments of each call.
fn calls(messages: &[Message]) -> Value {
    let contents = messages.iter().flat_map(|one| &one.contents);
    let calls = contents.filter_map(Content::as_function_call);
    let calls = calls.map(|call| {
        let arguments = call.arguments_map();
        json!([call.call_id, call.name, arguments])
    });
    calls.collect()
}

#[tokio::test]
async fn model_response_codec_reconciles_tool_calls_and_finish_reason() {
    let response = ChatResponse {
        finish_reason: Some(FinishReason::STOP),
        ..ChatResponse::new(vec![
            said(
                "a",
                vec![call("kept", "{}"), call("updated", r#"{"city": "Paris"}"#)],
            ),
            said("b", vec!["Checking".into(), call("removed", "{}")]),
        ])
    };
    let new = json!({
        "content": "Checking",
        "finish_reason": "tool_calls",
        "tool_calls": [
            {"id": "kept", "name": "forecast", "args": {}},
            {"id": "updated", "name": "forecast", "args": {"city": "Berlin"}},
            {"id": "added", "name": "current_time", "args": {"timezone": null}},
        ],
    });
    let answer = changed(response, "$target", new).await;
    assert_eq!(answer.finish_reason, Some(FinishReason::TOOL_CALLS));
    let expected = json!([
        ["kept", "forecast", {}],
        ["updated", "forecast", {"city": "Berlin"}],
        ["added", "current_time", {"timezone": null}],
    ]);
    assert_eq!(calls(&answer.messages), expected);
    // The new call is in the last message, and both messages keep their ids and their texts.
    let expected = json!([["assistant", "a", ""], ["assistant", "b", "Checking"]]);
    assert_eq!(brief(&answer.messages), expected);
    assert_eq!(answer.messages[1].contents.len(), 2);
}

/// A hook that writes what is there already changes nothing: also what the provider said about the answer stays.
#[tokio::test]
async fn model_response_codec_unchanged_transform_preserves_response() {
    let mut text = Content::text("Original");
    text.raw = Raw::new(json!({"from": "the provider"}));
    let response = ChatResponse {
        finish_reason: Some(FinishReason::STOP),
        ..ChatResponse::new(vec![said("a", vec![text])])
    };
    let same = change("post_model_call", "$target.content", "Original");
    let plain = after(response.clone(), Allow::default()).await.unwrap();
    let answer = after(response.clone(), same).await.unwrap();
    assert_eq!(answer.messages, plain.messages);
    assert_eq!(answer.messages[0].contents, response.messages[0].contents);
    assert!(!answer.messages[0].contents[0].raw.is_empty());
    assert_eq!(answer.finish_reason, Some(FinishReason::STOP));
}

#[tokio::test]
async fn model_response_codec_renames_tool_call_without_replacing_other_messages() {
    let response = ChatResponse::new(vec![
        said("a", vec!["Checking availability".into()]),
        said("b", vec![call("call-1", r#"{"item": "notebook"}"#)]),
    ]);
    let answer = changed(
        response,
        "$target.tool_calls[0].name",
        json!("check_inventory"),
    )
    .await;
    let expected = json!([
        ["assistant", "a", "Checking availability"],
        ["assistant", "b", ""]
    ]);
    assert_eq!(brief(&answer.messages), expected);
    let expected = json!([["call-1", "check_inventory", {"item": "notebook"}]]);
    assert_eq!(calls(&answer.messages), expected);
}

#[tokio::test]
async fn model_response_codec_creates_assistant_message_for_tool_only_response() {
    let new = json!([{"id": "call", "name": "forecast", "args": {}}]);
    let answer = changed(ChatResponse::default(), "$target.tool_calls", new).await;
    assert_eq!(answer.messages.len(), 1);
    assert_eq!(answer.messages[0].role, Role::ASSISTANT);
    assert_eq!(calls(&answer.messages), json!([["call", "forecast", {}]]));
}

#[tokio::test]
async fn model_response_codec_retains_tool_calls_when_visible_content_changes() {
    for (new, text) in [
        (json!(null), ""),
        (json!("Updated answer"), "Updated answer"),
    ] {
        let contents = vec!["Original answer".into(), call("call", "{}")];
        let response = ChatResponse::new(vec![said("a", contents)]);
        let answer = changed(response, "$target.content", new).await;
        assert_eq!(answer.messages.len(), 1);
        assert_eq!(answer.messages[0].role, Role::ASSISTANT);
        assert_eq!(answer.text(), text);
        assert_eq!(calls(&answer.messages), json!([["call", "forecast", {}]]));
    }
}

#[tokio::test]
async fn model_response_codec_writes_back_structured_content() {
    let new = json!([{"role": "system", "content": "Context"}, {"content": "Replacement"}]);
    let answer = changed(say("Original"), "$target.content", new).await;
    let expected = json!([
        ["system", null, "Context"],
        ["assistant", null, "Replacement"]
    ]);
    assert_eq!(brief(&answer.messages), expected);
}

#[tokio::test]
async fn response_content_write_back_defaults_missing_role_to_assistant_matching_python() {
    let new = json!([{"content": "rewritten"}]);
    let answer = changed(say("original"), "$target.content", new).await;
    let expected = json!([["assistant", null, "rewritten"]]);
    assert_eq!(brief(&answer.messages), expected);
}

#[tokio::test]
async fn model_response_codec_rejects_malformed_response_updates() {
    let cases = [
        (json!(["replacement"]), NO_OBJECT),
        (
            json!({"content": "Original", "tool_calls": [], "finish_reason": 4}),
            "finish_reason a string",
        ),
        (
            json!({"content": false, "tool_calls": [], "finish_reason": "stop"}),
            "unsupported content",
        ),
        (
            json!({"content": [{"role": "assistant"}], "tool_calls": [], "finish_reason": "stop"}),
            "without role/content",
        ),
    ];
    for (new, expected) in cases {
        let error = refused(say("Original"), "$target", new).await;
        assert!(error.contains(expected), "{error}");
    }
}

#[tokio::test]
async fn tool_call_transform_validation_fails_closed_on_malformed_shapes() {
    let cases = [
        json!([{"id": "", "name": "tool", "args": {}}]),
        json!([{"id": 1, "name": "tool", "args": {}}]),
        json!([{"name": "tool", "args": {}}]),
        json!([{"id": "c1", "name": "", "args": {}}]),
        json!([{"id": "c1", "args": {}}]),
        json!([{"id": "c1", "name": "tool"}]),
        json!([{"id": "c1", "name": "tool", "args": "nope"}]),
        json!([{"id": "c1", "name": "a", "args": {}}, {"id": "c1", "name": "b", "args": {}}]),
        json!({"id": "c1", "name": "tool", "args": {}}),
        json!(["tool"]),
    ];
    for new in cases {
        let error = refused(say("text"), "$target.tool_calls", new.clone()).await;
        assert!(
            error.contains("post_model_call transform"),
            "{new}: {error}"
        );
    }
}

/// The token counts of an answer as the hooks see them.
async fn usage(counts: &[(&'static str, i64)]) -> Value {
    let mut usage = UsageDetails::new();
    for (name, count) in counts {
        usage.set(*name, *count);
    }
    let response = ChatResponse {
        usage_details: Some(usage),
        ..say("hi")
    };
    let guard = Allow::default();
    let agent = agent(&FakeClient::new([response]), hooks(guard.clone()));
    play(agent.run("hi"), false).await.end.unwrap();
    let event = guard.at("post_model_call").remove(0);
    event.get("usage").cloned().unwrap_or_default()
}

#[tokio::test]
async fn wire_usage_includes_reported_counts_only() {
    let one = [("output_token_count", 0)];
    assert_eq!(usage(&one).await, json!({"output_token_count": 0}));
    let several = [
        ("input_token_count", 12),
        ("output_token_count", 0),
        ("total_token_count", 12),
        ("cached_tokens", 5),
    ];
    let expected = json!({
        "input_token_count": 12,
        "output_token_count": 0,
        "total_token_count": 12,
        "cached_tokens": 5,
    });
    assert_eq!(usage(&several).await, expected);
}

#[tokio::test]
async fn wire_usage_distinguishes_unreported_from_zero_counts() {
    assert_eq!(usage(&[]).await, json!(null));
    let zero = usage(&[("total_token_count", 0)]).await;
    assert_eq!(zero, json!({"total_token_count": 0}));
}

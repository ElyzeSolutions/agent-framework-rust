//! Calls of tools whose arguments come in pieces.

use agent_framework_core::types::{Content, MergeMode, Message};
use agent_framework_testkit::Act;
use serde_json::{Value, json};

use super::{DIVERGENT, count, deltas, read, with_mode};
use crate::support::cites::update;
use crate::support::{
    Caller, Reply, agent, call, content, host, messages, of_type, parse, stream, text, types,
};
use crate::test_responses::test_non_streaming::tools::{SECRET, failed_call};
use agent_framework_core::types::Role;

const SEATTLE: &str = "{\"location\":\"Seattle\"}";

/// The arguments of each call that ended.
pub(super) fn arguments(reply: &Reply) -> Vec<Value> {
    let events = reply.events_of("response.function_call_arguments.done");
    events
        .iter()
        .map(|event| event["arguments"].clone())
        .collect()
}

/// One call in pieces, then its result.
fn weather(pieces: &[(&str, MergeMode)]) -> Act {
    let piece = |(text, mode): &(&str, MergeMode)| {
        vec![with_mode(call("call_1", "get_weather", json!(text)), *mode)]
    };
    let mut updates: Vec<Vec<Content>> = pieces.iter().map(piece).collect();
    updates.push(vec![Content::function_result("call_1", "Sunny.")]);
    stream(updates)
}

#[tokio::test]
async fn test_function_call_streaming() {
    let reply = read(stream(vec![
        vec![call("call_1", "search", json!("{\"q\":"))],
        vec![call("call_1", "search", json!(" \"hello\"}"))],
    ]))
    .await;
    // The host cannot run the call, so the turn ends here. The caller only sees it.
    reply.complete();
    assert_eq!(deltas(&reply, "function_call_arguments").len(), 2);
    assert_eq!(arguments(&reply), ["{\"q\": \"hello\"}"]);
}

#[tokio::test]
async fn test_function_call_replace_snapshot_not_appended() {
    let pieces = [
        ("{", MergeMode::Append),
        ("\"location\":\"Seattle\"}", MergeMode::Append),
        (SEATTLE, MergeMode::Replace),
    ];
    let reply = read(weather(&pieces)).await;
    assert_eq!(deltas(&reply, "function_call_arguments").len(), 2);
    assert_eq!(arguments(&reply), [SEATTLE]);
    let item = &reply.output_of("function_call")[0];
    assert_eq!(item["arguments"], SEATTLE);
    assert_eq!(item["status"], "completed");
}

#[tokio::test]
async fn test_function_call_replace_snapshot_extends_fragments() {
    let pieces = [("{\"loc", MergeMode::Append), (SEATTLE, MergeMode::Replace)];
    let reply = read(weather(&pieces)).await;
    let expected = ["{\"loc", "ation\":\"Seattle\"}"];
    assert_eq!(deltas(&reply, "function_call_arguments"), expected);
    assert_eq!(arguments(&reply), [SEATTLE]);
}

#[tokio::test]
async fn test_function_call_replace_snapshot_without_fragments() {
    let reply = read(weather(&[(SEATTLE, MergeMode::Replace)])).await;
    assert_eq!(deltas(&reply, "function_call_arguments"), [SEATTLE]);
    assert_eq!(arguments(&reply), [SEATTLE]);
}

#[tokio::test]
async fn test_function_call_divergent_snapshot_fails_stream() {
    let pieces = [
        ("{\"a\":1", MergeMode::Append),
        ("{\"b\":2}", MergeMode::Replace),
    ];
    let reply = read(weather(&pieces)).await;
    reply.assert_failure("server_error", DIVERGENT);
}

#[tokio::test]
async fn test_function_call_without_arguments_emits_no_empty_delta() {
    let reply = read(stream(vec![
        vec![content(
            json!({"type": "function_call", "call_id": "call_5", "name": "ping"}),
        )],
        vec![Content::function_result("call_5", "pong")],
    ]))
    .await;
    assert!(deltas(&reply, "function_call_arguments").is_empty());
    assert_eq!(arguments(&reply), [""]);
}

#[tokio::test]
async fn test_non_streaming_function_call_replace_snapshot_not_appended() {
    let act = weather(&[("{", MergeMode::Append), (SEATTLE, MergeMode::Replace)]);
    let reply = Caller::local(host(&agent(act))).say("Hello", false).await;
    let calls = reply.output_of("function_call");
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0]["arguments"], SEATTLE);
}

#[tokio::test]
async fn test_function_result_omits_internal_exception() {
    let reply = read(messages(failed_call())).await;
    assert!(reply.body.contains("Error: Function failed."));
    assert!(!reply.body.contains(SECRET));
}

/// The call that the caller has to run, as the agent says it at the end.
fn waiting(arguments: Value) -> Content {
    content(json!({
        "type": "function_call", "id": "call_1", "call_id": "call_1", "name": "search",
        "arguments": arguments, "user_input_request": true,
    }))
}

fn begun(reply: &Reply) -> Vec<Value> {
    let items = reply.events_of("response.output_item.added").into_iter();
    let items: Vec<Value> = items.map(|event| event["item"].clone()).collect();
    of_type(&items, "function_call")
}

#[tokio::test]
async fn test_declaration_only_metadata_replay_requires_none_arguments() {
    for (last, expected) in [(Value::Null, 1), (json!(""), 2)] {
        let agent = agent(stream(vec![
            vec![call("call_1", "search", json!("{\"q\": \"hello\"}"))],
            vec![text("Waiting for the result")],
            vec![waiting(last)],
        ]));
        let reply = Caller::local(parse(host(&agent))).say("Hello", true).await;
        assert_eq!(begun(&reply).len(), expected);
    }
}

#[tokio::test]
async fn test_function_call_id_can_be_reused_after_terminal_result() {
    let first = call("call_1", "search", json!("{\"q\": \"first\"}"));
    let result = Content::function_result("call_1", "first result");
    let agent = agent(Act::Stream(vec![
        update(Role::ASSISTANT, None, vec![first]),
        update(Role::TOOL, None, vec![result]),
        update(Role::ASSISTANT, None, vec![waiting(Value::Null)]),
    ]));
    let reply = Caller::local(parse(host(&agent))).say("Hello", true).await;
    let items = begun(&reply);
    assert_eq!(items.len(), 2);
    assert!(items.iter().all(|item| item["call_id"] == "call_1"));
}

#[tokio::test]
async fn test_function_call_streaming_serializes_dataclass_arguments() {
    let answer = agent_framework_core::types::AgentResponse::new(vec![Message::assistant(
        "Need more details",
    )]);
    let given = json!({"agent_response": answer});
    let reply = read(stream(vec![vec![call(
        "call_1",
        "handoff_to_refund",
        given.clone(),
    )]]))
    .await;
    let arguments = arguments(&reply);
    assert_eq!(arguments.len(), 1);
    let arguments: Value = serde_json::from_str(arguments[0].as_str().unwrap()).unwrap();
    assert_eq!(arguments, given);
}

#[tokio::test]
async fn test_different_function_call_ids_produce_separate_items() {
    let reply = read(stream(vec![
        vec![call("call_1", "func_a", json!("{\"x\":1}"))],
        vec![call("call_2", "func_b", json!("{\"y\":2}"))],
    ]))
    .await;
    assert_eq!(count(&reply, "response.output_item.added"), 2);
    assert_eq!(arguments(&reply).len(), 2);
}

fn mcp(id: Option<&str>, server: &str, arguments: &str) -> Vec<Content> {
    vec![content(json!({
        "type": "mcp_server_tool_call", "call_id": id, "tool_name": "search", "server_name": server,
        "arguments": arguments,
    }))]
}

#[tokio::test]
async fn test_mcp_tool_call_streaming() {
    let reply = read(stream(vec![
        mcp(None, "my_server", "{\"query\":"),
        mcp(None, "my_server", " \"test\"}"),
    ]))
    .await;
    let calls = reply.output_of("mcp_call");
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0]["arguments"], "{\"query\": \"test\"}");
    assert_eq!(count(&reply, "response.output_item.added"), 1);
    assert_eq!(count(&reply, "response.output_item.done"), 1);
}

#[tokio::test]
async fn test_mcp_tool_call_and_result_streaming_emit_single_completed_mcp_call() {
    let result = content(json!({
        "type": "mcp_server_tool_result", "call_id": "mcp_abc123",
        "output": [{"type": "text", "text": "found 10 cats"}],
    }));
    let reply = read(stream(vec![
        mcp(Some("mcp_abc123"), "api_specs", "{\"q\":"),
        mcp(Some("mcp_abc123"), "api_specs", " \"cats\"}"),
        vec![result],
    ]))
    .await;
    let done = reply.events_of("response.output_item.done");
    assert_eq!(done.len(), 1);
    let item = &done[0]["item"];
    assert_eq!(types(std::slice::from_ref(item)), ["mcp_call"]);
    assert_eq!(item["id"], "mcp_abc123");
    assert_eq!(item["output"], "found 10 cats");
}

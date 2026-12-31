//! `test_request.py`: one request, for a parser and for a function that makes an agent.

mod addresses;
mod filters;
mod options;

use agent_framework_core::ChatOptions;
use agent_framework_core::types::JsonMap;
use agent_framework_foundry_hosting::{
    CallId, ExtraFields, HostConfig, ParsedAgentRequest, RequestContext, RequestScope,
};
use agent_framework_foundry_hosting_responses::testkit::extra_fields;
use agent_framework_foundry_hosting_responses::{InputFilter, ResponsesRequest};
use agent_framework_testkit::Logs;
use serde_json::{Value, json};

use crate::support::sessions::Sessions;
use crate::support::{Caller, hosted, map, says};

fn request_with(body: Value, items: &[Value]) -> ResponsesRequest {
    let context = RequestContext {
        user_id: Some("user".into()),
        call_id: Some(CallId::new("call")),
        client_headers: [("x-client-tenant".to_owned(), "contoso".to_owned())].into(),
        ..RequestContext::default()
    };
    let config: HostConfig = hosted("sandbox");
    let scope = RequestScope::new(&config, &context, None).unwrap();
    let items: Vec<JsonMap> = items.iter().cloned().map(map).collect();
    ResponsesRequest::new(map(body), scope, context, "outer-id", items)
}

fn request(items: &[Value]) -> ResponsesRequest {
    request_with(json!({"input": "current"}), items)
}

fn message(role: &str, parts: Value) -> Value {
    json!({"type": "message", "role": role, "content": parts})
}

#[test]
fn test_response_extra_fields_names_unconsumed_settings_without_inspecting_extra_body() {
    let body = json!({
        "input": "hello", "model": "test-model", "metadata": {"source": "caller"}, "store": true,
        "stream": false, "background": false, "conversation": "outer-conversation",
        "previous_response_id": null, "agent_session_id": "forged-sandbox", "max_output_tokens": 300,
        "temperature": null, "reasoning": {"effort": "high"},
        "extra_body": {"max_tokens": 150, "session_id": "forged"}, "user": "caller",
        "stream_options": {"include_obfuscation": true},
    });
    let mut names = extra_fields(&map(body));
    names.sort_unstable();
    let expected = [
        "extra_body",
        "max_output_tokens",
        "reasoning",
        "stream_options",
        "user",
    ];
    assert_eq!(names, expected);
    assert!(extra_fields(&map(json!({"input": "hi", "model": "m"}))).is_empty());
}

#[test]
fn test_response_request_copies_the_payload() {
    let body = json!({"input": "hello", "metadata": {"source": "caller"}});
    let mut request = request_with(body, &[]);
    request.is_recovery = true;
    let mut options = request.options().unwrap();
    options.metadata["source"] = json!("copied");
    assert_eq!(request.raw_request["metadata"], json!({"source": "caller"}));
    assert_eq!(request.scope.session_id(), "sandbox");
    assert_eq!(&*request.response_id, "outer-id");
    let copy = request.clone();
    assert!(copy.is_recovery);
    assert_eq!(copy.client_headers()["x-client-tenant"], "contoso");
}

/// Answers to questions of the agent are not a part of the messages. The host reads them.
#[test]
fn test_explicit_message_migration_helper_converts_only_current_turn() {
    let current = message("user", json!([{"type": "input_text", "text": "current"}]));
    let approval = json!({
        "type": "mcp_approval_response", "approval_request_id": "pending", "approve": true,
    });
    let messages = request(&[current, approval]).input_messages(&InputFilter::default());
    let messages = messages.unwrap();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].text(), "current");
}

/// A name of a stored item is replaced one time, before the parser. The body stays as it was.
#[tokio::test]
async fn test_prepared_input_resolves_references_once_and_keeps_sdk_items_unchanged() {
    let sessions = Sessions::default();
    let agent = says("resolved");
    let host = crate::support::host(&agent).sessions(std::sync::Arc::new(sessions));
    let caller = Caller::local(host.parse_input(|request| async move {
        let raw = request.raw_request["input"][0]["type"].as_str();
        if raw == Some("item_reference") {
            assert_eq!(request.input_items()[0]["type"], "message");
            let messages = request.input_messages(&InputFilter::default().roles(["assistant"]))?;
            assert_eq!(messages[0].text(), "resolved");
        }
        let messages = request.input_messages(&InputFilter::default())?;
        Ok(ParsedAgentRequest::new(messages))
    }));
    let first = caller.say("first", false).await;
    let id = first.output()[0]["id"].clone();
    let body = json!({"model": "test-model", "input": [{"type": "item_reference", "id": id}]});
    caller.send(body).await.complete();
    assert_eq!(agent.inputs()[1], ["resolved"]);
}

#[test]
fn test_extra_fields_policy_warns_ignores_or_rejects() {
    let logs = Logs::start();
    ExtraFields::Ignore
        .check(["temperature"], "Responses")
        .unwrap();
    ExtraFields::Warn.check([], "Responses").unwrap();
    assert!(logs.texts().is_empty());
    let names = ["tools", "temperature"];
    ExtraFields::Warn.check(names, "Responses").unwrap();
    let expected = "These Responses request fields are not allowed by the default input parser: temperature, tools.";
    assert!(logs.warnings().join("\n").contains(expected));
    let error = ExtraFields::Refuse.check(["temperature"], "Invocations");
    let error = agent_framework_core::types::Error::from(error.unwrap_err());
    assert!(error.message().contains("Supply parse_input"));
}

#[test]
fn test_parsed_hosted_agent_request_accepts_typed_messages() {
    let options = ChatOptions {
        temperature: Some(0.5),
        ..ChatOptions::default()
    };
    let first = ParsedAgentRequest::new("hello");
    assert_eq!(first.messages[0].text(), "hello");
    assert_eq!((first.stream, first.background), (None, None));
    let second = ParsedAgentRequest::new("world").with_options(options);
    let second = second.with_stream(true).with_background(false);
    assert_eq!(second.options.temperature, Some(0.5));
    assert_eq!(first.options.temperature, None);
    assert_eq!(
        (second.stream, second.background),
        (Some(true), Some(false))
    );
}

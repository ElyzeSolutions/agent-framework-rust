//! A tool of the service: the loop never runs it, and the service gets the decision.

use agent_framework_core::types::{Content, Message};
use agent_framework_testkit::{FakeClient, answer, say, tool};
use serde_json::json;

use super::super::call;
use super::{
    DONE, alone, asked, assistant, guarded, hosted_call, is_idle, sent_kinds, shape, user, yes,
};

const REQUEST: &str = "function_approval_request";
const RESPONSE: &str = "function_approval_response";

/// A tool that must not run in these tests.
fn local() -> agent_framework_core::Tool {
    tool("local_function", &["arg1"], |arguments| {
        format!("Local {}", super::super::arg(arguments, "arg1"))
    })
}

fn docs_request(call_id: &str, query: &str) -> Content {
    let arguments = json!({"query": query});
    let call = hosted_call(
        call_id,
        "microsoft_docs_search",
        arguments,
        "Microsoft_Learn_MCP",
    );
    Content::approval_request(call_id, call)
}

#[tokio::test]
async fn test_hosted_tool_approval_response() {
    let tools = [local()];
    let hosted = Content::function_call("hosted_1", "hosted_function", r#"{"arg1": "value"}"#);
    let answer = Content::approval_response("approval_1", true, Some(hosted));
    let client = FakeClient::new([say(DONE)]);
    let played = alone(&client, &tools, vec![user(vec![answer])], false).await;
    assert_eq!(played.response().text(), DONE);
    assert_eq!(tools[0].call_count(), 0);
}

#[tokio::test]
async fn test_hosted_mcp_approval_response_passthrough() {
    let request = docs_request("mcpr_abc123", "azure storage");
    let input = vec![
        Message::user("Search docs for azure storage"),
        assistant(vec![request.clone()]),
        user(vec![yes(&request)]),
    ];
    let client = FakeClient::new([say("Here are the docs results.")]);
    let played = alone(&client, &[local()], input.clone(), false).await;
    assert_eq!(played.response().text(), "Here are the docs results.");
    let requests = client.requests();
    let sent: Vec<Message> = requests[0].messages.visible().cloned().collect();
    assert_eq!(shape(&sent), [vec!["text"], vec![REQUEST], vec![RESPONSE]]);
    assert_eq!(sent, input);
}

/// What the service gets of an answer without a session: only a decision about its own tool.
async fn passes(request: &Content) -> bool {
    let client = FakeClient::new([say(DONE)]);
    let input = vec![Message::user("go"), user(vec![yes(request)])];
    let played = alone(&client, &[], input, false).await;
    assert_eq!(played.response().text(), DONE);
    sent_kinds(&client).contains(&RESPONSE.to_owned())
}

#[tokio::test]
async fn test_is_hosted_tool_approval_with_server_label() {
    assert!(passes(&docs_request("mcpr_abc", "")).await);
}

#[tokio::test]
async fn test_is_hosted_tool_approval_without_server_label() {
    let regular = Content::function_call("call_1", "my_func", "{}");
    assert!(!passes(&Content::approval_request("call_1", regular)).await);
}

#[tokio::test]
async fn test_mixed_local_and_hosted_approval_flow() {
    let (tool, calls) = guarded("local_function");
    let call = call("call_local", "local_function", "test");
    let hosted = docs_request("mcpr_hosted", "azure");
    let input = vec![
        Message::user("Search docs and run local"),
        assistant(vec![call.clone(), hosted.clone()]),
        user(vec![Content::approval_response(
            "call_local",
            true,
            Some(call.clone()),
        )]),
        user(vec![yes(&hosted)]),
    ];
    let client = FakeClient::new([answer(vec![call]), say("Done with both tools.")]);
    let played = alone(&client, &[tool], input, false).await;
    // The answer for the local tool has no session, so the model gets no result and asks again.
    assert_eq!(asked(&played.response().messages).len(), 1);
    assert!(is_idle(&calls));
    let sent = sent_kinds(&client);
    let count = |name: &str| sent.iter().filter(|kind| *kind == name).count();
    assert_eq!((count(REQUEST), count(RESPONSE)), (1, 1));
}

#[tokio::test]
async fn test_hosted_approval_response_passes_through_without_session() {
    let call = hosted_call("hosted-call", "hosted_tool", json!({}), "hosted_server");
    assert!(passes(&Content::approval_request("hosted-occurrence", call)).await);
}

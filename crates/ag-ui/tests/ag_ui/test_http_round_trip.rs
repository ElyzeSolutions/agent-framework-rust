//! From the request to the bytes of the answer, and back to events.

use agent_framework_ag_ui::AgUiAgent;

use crate::support::*;

async fn post(contents: &[Value], body: &Value) -> Answered {
    let agent = AgUiAgent::new(Stub::new(&updates(contents)));
    send(&endpoint(agent), body).await
}

fn hello() -> Value {
    json!({"messages": [{"role": "user", "content": "Hello"}], "threadId": "thread-http", "runId": "run-http"})
}

#[tokio::test]
async fn test_agentic_chat_sse_round_trip() {
    let answer = post(&[said("Hi there!")], &hello()).await;
    assert_eq!(answer.status, 200);
    assert!(answer.header("content-type").contains("text/event-stream"));
    let events = answer.events();
    sound(&events);
    in_order(
        &events,
        &[
            "RUN_STARTED",
            "TEXT_MESSAGE_START",
            "TEXT_MESSAGE_CONTENT",
            "TEXT_MESSAGE_END",
            "MESSAGES_SNAPSHOT",
            "RUN_FINISHED",
        ],
    );
}

#[tokio::test]
async fn test_tool_call_sse_round_trip() {
    let contents = [
        called("get_weather", "call-1", r#"{"city": "SF"}"#),
        gave("call-1", "72°F"),
        said("It's warm!"),
    ];
    let events = post(&contents, &hello()).await.events();
    sound(&events);
    let start = first(&events, "TOOL_CALL_START");
    assert_eq!(start["toolCallName"], "get_weather");
    assert_eq!(start["toolCallId"], "call-1");
}

#[tokio::test]
async fn test_sse_event_encoding_fidelity() {
    let events = post(&[said("Hello world")], &hello()).await.events();
    assert!(len(&events) > 0);
    assert!(items(&events).all(|event| event["type"].is_string()));
    has_type(&events, "RUN_STARTED");
    has_type(&events, "RUN_FINISHED");
}

#[tokio::test]
async fn test_camel_case_request_fields_accepted() {
    let body = json!({
        "messages": [{"role": "user", "content": "hi"}],
        "runId": "camel-run",
        "threadId": "camel-thread",
    });
    let events = post(&[said("ok")], &body).await.events();
    bookends(&events);
    let start = first(&events, "RUN_STARTED");
    assert_eq!(
        [&start["runId"], &start["threadId"]],
        ["camel-run", "camel-thread"]
    );
}

#[tokio::test]
async fn test_empty_messages_returns_valid_sse() {
    let answer = post(&[said("ok")], &json!({"messages": []})).await;
    assert_eq!(answer.status, 200);
    bookends(&answer.events());
}

#[tokio::test]
async fn test_sse_response_headers() {
    let answer = post(&[said("ok")], &hello()).await;
    assert_eq!(
        answer.header("content-type"),
        "text/event-stream; charset=utf-8"
    );
    assert_eq!(answer.header("cache-control"), "no-cache");
}

#[tokio::test]
async fn test_mcp_tool_call_sse_round_trip() {
    let call = json!([{
        "type": "mcp_server_tool_call", "call_id": "mcp-1", "tool_name": "search", "server_name": "brave",
        "arguments": {"query": "weather"},
    }]);
    let result = json!([mcp_result("mcp-1", json!({"results": ["sunny"]}))]);
    let answer = post(&[call, result, said("It's sunny!")], &hello()).await;
    assert_eq!(answer.status, 200);
    let events = answer.events();
    sound(&events);
    let start = first(&events, "TOOL_CALL_START");
    assert_eq!(start["toolCallName"], "search");
    assert_eq!(start["toolCallId"], "mcp-1");
    let result = first(&events, "TOOL_CALL_RESULT");
    assert!(text(&result["content"]).contains("sunny"));
}

fn thought(id: &str, text: &str, hidden: Option<&str>) -> Value {
    json!([{"type": "text_reasoning", "id": id, "text": text, "protected_data": hidden}])
}

#[tokio::test]
async fn test_text_reasoning_sse_round_trip() {
    let thought = thought(
        "reason-1",
        "The user wants weather info, I should use a tool.",
        None,
    );
    let answer = post(&[thought, said("Let me check the weather.")], &hello()).await;
    assert_eq!(answer.status, 200);
    let events = answer.events();
    sound(&events);
    has_type(&events, "REASONING_START");
    has_type(&events, "REASONING_END");
    let parts = of_type(&events, "REASONING_MESSAGE_CONTENT");
    assert_eq!(len(&parts), 1);
    assert!(text(&parts[0]["delta"]).contains("weather"));
}

#[tokio::test]
async fn test_text_reasoning_with_encrypted_value_sse_round_trip() {
    let hidden = "encrypted-payload-abc123";
    let thought = thought("reason-enc", "visible reasoning", Some(hidden));
    let answer = post(&[thought, said("Done.")], &hello()).await;
    assert_eq!(answer.status, 200);
    let events = answer.events();
    bookends(&events);
    no_error(&events);
    let encrypted = of_type(&events, "REASONING_ENCRYPTED_VALUE");
    assert_eq!(len(&encrypted), 1);
    assert_eq!(encrypted[0]["encryptedValue"], hidden);
    assert_eq!(encrypted[0]["entityId"], "reason-enc");
    assert_eq!(encrypted[0]["subtype"], "message");
}

#[tokio::test]
async fn test_workflow_sse_round_trip() {
    let greeter = workflow::yields(vec![workflow::say("Hello from workflow!")]);
    let answer = send(&endpoint(greeter), &hello()).await;
    assert_eq!(answer.status, 200);
    let events = answer.events();
    bookends(&events);
    no_error(&events);
    texts_balanced(&events);
    has_type(&events, "STEP_STARTED");
}

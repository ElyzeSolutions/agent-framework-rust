//! `AGUIHttpService`: one request, and its events.

use agent_framework_ag_ui::{
    AgUiConnection, Endpoint, Interrupt, ResumeEntry, ResumeStatus, RunCall, RunInput,
    read_interrupts, read_resume,
};
use agent_framework_core::types::{Error, ErrorKind, Message};
use agent_framework_testkit::{FakeTransport, HttpReply, Logs};
use agent_framework_transport::{ServiceError, Transport};
use agent_framework_workflows::Executor;
use http::StatusCode;

use crate::support::*;

fn sample_events() -> Value {
    json!([
        {"type": "RUN_STARTED", "threadId": "thread_123", "runId": "run_456"},
        {"type": "TEXT_MESSAGE_START", "messageId": "msg_1", "role": "assistant"},
        {"type": "TEXT_MESSAGE_CONTENT", "messageId": "msg_1", "delta": "Hello"},
        {"type": "TEXT_MESSAGE_CONTENT", "messageId": "msg_1", "delta": " world"},
        {"type": "TEXT_MESSAGE_END", "messageId": "msg_1"},
        {"type": "RUN_FINISHED", "threadId": "thread_123", "runId": "run_456"},
    ])
}

fn service(transport: impl Transport + 'static) -> AgUiConnection {
    AgUiConnection::new("http://localhost:8888/", transport)
}

fn run(messages: &Value) -> RunCall {
    RunCall::new("thread_123", "run_456", objects(messages))
}

/// The body that the server gets for this run.
async fn sent(call: &RunCall) -> Value {
    let transport = FakeTransport::new();
    let events = post(&service(transport.clone()), call).await.unwrap();
    assert_eq!(events, Vec::<Value>::new());
    transport.bodies().remove(0)
}

fn status_of(error: &Error) -> Option<StatusCode> {
    error
        .downcast_ref::<ServiceError>()
        .and_then(|cause| cause.status)
}

#[test]
fn test_http_service_initialization() {
    // The default client and the one of the program.
    let client = agent_framework_ag_ui::AgUiChatClient::builder("http://localhost:8888/");
    let client = client.build().unwrap();
    assert_eq!(client.connection().endpoint(), "http://localhost:8888");
    assert_eq!(client.connection().server_address(), Some("localhost"));
    let service = service(FakeTransport::new());
    assert_eq!(service.endpoint(), "http://localhost:8888");
}

#[test]
fn test_http_service_strips_trailing_slash() {
    let service = service(FakeTransport::new());
    assert_eq!(service.endpoint(), "http://localhost:8888");
}

#[tokio::test]
async fn test_post_run_successful_streaming() {
    let transport = server(&sample_events());
    let service = AgUiConnection::new("http://localhost:8888/agents/run/", transport.clone());
    let call = run(&json!([{"role": "user", "content": "Hello"}]));
    let events = post(&service, &call).await.unwrap();
    assert_eq!(Value::from(events), sample_events());
    assert_eq!(transport.paths(), ["POST run"]);
    assert_eq!(transport.sent()[0].headers["accept"], "text/event-stream");
}

#[tokio::test]
async fn test_post_run_with_state_tools_and_interrupts() {
    let state = json!({"user_context": {"name": "Alice"}});
    let tools = json!([{"type": "function", "function": {"name": "test_tool"}}]);
    let mut call = run(&json!([]));
    call.state = Some(object(&state));
    call.tools = items(&tools).cloned().collect();
    let questions = json!([{"id": "req_1", "type": "request_info"}]);
    call.available_interrupts = Some(read_interrupts(&questions).unwrap());
    let resume = json!({"interrupts": [{"id": "req_1", "value": "approved"}]});
    call.resume = Some(read_resume(resume).unwrap());

    let body = sent(&call).await;

    assert_eq!(body["state"], state);
    assert_eq!(body["tools"], tools);
    assert_eq!(
        body["availableInterrupts"],
        json!([{"id": "req_1", "reason": "input_required"}])
    );
    assert_eq!(
        body["resume"],
        json!([{"interruptId": "req_1", "status": "resolved", "payload": "approved"}])
    );
}

#[tokio::test]
async fn test_post_run_serializes_typed_interrupts_and_resume_with_protocol_aliases() {
    let mut call = run(&json!([]));
    call.available_interrupts = Some(vec![Interrupt {
        id: "approval_1".to_owned(),
        reason: "tool_call".to_owned(),
        tool_call_id: Some("call_1".to_owned()),
        response_schema: Some(object(&json!({"type": "object"}))),
        ..Interrupt::default()
    }]);
    call.resume = Some(vec![ResumeEntry {
        interrupt_id: "approval_1".to_owned(),
        status: ResumeStatus::Resolved,
        payload: Some(json!({"approved": true})),
        metadata: None,
    }]);

    let body = sent(&call).await;

    assert_eq!(
        body["availableInterrupts"],
        json!([{
            "id": "approval_1",
            "reason": "tool_call",
            "toolCallId": "call_1",
            "responseSchema": {"type": "object"},
        }])
    );
    assert_eq!(
        body["resume"],
        json!([{"interruptId": "approval_1", "status": "resolved", "payload": {"approved": true}}])
    );
}

#[tokio::test]
async fn test_post_run_serializes_legacy_single_resume_mapping_as_canonical_list() {
    let mut call = run(&json!([]));
    let resume = json!({"id": "approval_1", "value": {"approved": true}});
    call.resume = Some(read_resume(resume).unwrap());
    assert_eq!(
        sent(&call).await["resume"],
        json!([{"interruptId": "approval_1", "status": "resolved", "payload": {"approved": true}}])
    );
}

#[tokio::test]
async fn test_post_run_serializes_legacy_interrupt_without_type() {
    let mut call = run(&json!([]));
    let questions = json!([{"id": "req_1", "value": {"prompt": "Choose"}}]);
    call.available_interrupts = Some(read_interrupts(&questions).unwrap());
    let body = sent(&call).await;
    assert_eq!(body["availableInterrupts"][0]["id"], "req_1");
    assert_eq!(body["availableInterrupts"][0]["reason"], "input_required");
}

#[tokio::test]
async fn test_post_run_http_error() {
    let answer = HttpReply::status(StatusCode::INTERNAL_SERVER_ERROR, "Internal Server Error");
    let service = service(FakeTransport::new().reply(answer));
    let error = post(&service, &run(&json!([]))).await.unwrap_err();
    assert_eq!(status_of(&error), Some(StatusCode::INTERNAL_SERVER_ERROR));
}

#[tokio::test]
async fn test_post_run_preserves_http_status_error() {
    for (status, kind) in [
        (StatusCode::UNAUTHORIZED, ErrorKind::ChatClientInvalidAuth),
        (StatusCode::FORBIDDEN, ErrorKind::ChatClientInvalidAuth),
        (StatusCode::TOO_MANY_REQUESTS, ErrorKind::ChatClient),
        (StatusCode::INTERNAL_SERVER_ERROR, ErrorKind::ChatClient),
    ] {
        let logs = Logs::start();
        let body = Gated::with_status(status);
        let service = AgUiConnection::new(ENDPOINT, body.clone());
        let error = post(&service, &run(&json!([]))).await.unwrap_err();
        assert_eq!(status_of(&error), Some(status));
        assert_eq!(error.kind(), kind);
        assert_eq!(body.parts(), 0, "nobody reads the body");
        assert!(!body.is_open());
        let text = format!("HTTP request failed: {}", status.as_u16());
        assert!(logs.lines().iter().any(|(_, line)| line.contains(&text)));
    }
}

#[tokio::test]
async fn test_post_run_invalid_json() {
    let body = "data: {invalid json}\n\ndata: {\"type\": \"RUN_FINISHED\"}\n";
    let transport = FakeTransport::new().reply(HttpReply::status(StatusCode::OK, body));
    let logs = Logs::start();
    let events = post(&service(transport), &run(&json!([]))).await.unwrap();
    assert_eq!(events, [json!({"type": "RUN_FINISHED"})]);
    let warnings = logs.warnings();
    assert_eq!(warnings.len(), 1);
    assert!(
        !warnings[0].contains("invalid json"),
        "the log has no content"
    );
}

#[tokio::test]
async fn test_post_run_accepts_data_lines_without_space() {
    let body = wire(&sample_events()).replace("data: ", "data:");
    let transport = FakeTransport::new().reply(HttpReply::status(StatusCode::OK, body));
    let events = post(&service(transport), &run(&json!([]))).await.unwrap();
    assert_eq!(Value::from(events), sample_events());
}

#[tokio::test]
async fn test_post_run_sends_required_run_input_defaults() {
    let tool = json!({"name": "lookup", "description": "Look up an item", "parameters": {"type": "object"}});
    for state in [
        json!(null),
        json!({}),
        json!({"counter": 1, "nested": {"value": null}}),
    ] {
        for tools in [json!([]), json!([tool])] {
            let mut call = RunCall::new("thread-1", "run-1", Vec::new());
            call.state = state.as_object().cloned();
            call.tools = items(&tools).cloned().collect();
            let body = sent(&call).await;
            assert_eq!(
                body,
                json!({
                    "threadId": "thread-1",
                    "runId": "run-1",
                    "messages": [],
                    "state": state,
                    "tools": tools,
                    "context": [],
                    "forwardedProps": null,
                })
            );
            let input: RunInput = serde_json::from_value(body).expect("a server reads it");
            assert_eq!(input.thread_id.as_deref(), Some("thread-1"));
            assert_eq!(input.state, state.as_object().cloned());
        }
    }
}

#[tokio::test]
async fn test_context_manager_with_external_client() {
    let transport = server(&sample_events());
    let service = service(transport.clone());
    post(&service, &run(&json!([]))).await.unwrap();
    drop(service);
    // The program still has its transport.
    let service = AgUiConnection::new(ENDPOINT, transport.clone());
    post(&service, &run(&json!([]))).await.unwrap();
    assert_eq!(transport.sent().len(), 2);
}

#[tokio::test]
async fn test_post_run_empty_response() {
    let events = post(&service(FakeTransport::new()), &run(&json!([]))).await;
    assert_eq!(events.unwrap(), Vec::<Value>::new());
}

/// Python gives the workflow no empty arguments. In Rust it gets no value that the client did not send.
#[tokio::test]
async fn test_post_run_preserves_workflow_invocation_defaults() {
    let seen = Ran::new();
    let values = seen.clone();
    let echo = Executor::builder("echo").on(move |messages: Vec<Message>, ctx: workflow::Open| {
        values.log(json!(ctx.values().unwrap().all_json()).to_string());
        ctx.output(messages.last().unwrap().text());
        async { Ok(()) }
    });
    let endpoint = Endpoint::builder(workflow::show(echo)).keepalive(None);
    let service = service(Direct(endpoint.single_user().build().unwrap()));
    let messages = json!([{"id": "m1", "role": "user", "content": "Hello"}]);
    let events = Value::from(post(&service, &run(&messages)).await.unwrap());
    is_over(&events);
    no_error(&events);
    assert_eq!(workflow::texts(&events), "Hello");
    assert_eq!(seen.all(), ["{}"]);
}

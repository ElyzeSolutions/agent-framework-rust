//! The server asks for a message of the model of the program.

use std::num::NonZeroU32;

use agent_framework_core::types::{
    ChatResponse, Content, Error, ErrorKind, FinishReason, JsonMap, Message, Result, Role,
};
use agent_framework_core::{BoxFuture, ChatOptions, Instructions, ToolChoice, Values};
use agent_framework_mcp::{McpError, Notice, Sampling, SamplingApproval};
use serde_json::{Value, json};
use tracing::Level;

use crate::support::fake::FakeServer;
use crate::support::model::FakeModel;
use crate::support::object;
use crate::support::record::Recorder;

const INVALID_REQUEST: i64 = -32600;
const INTERNAL_ERROR: i64 = -32603;

fn yes(_request: &JsonMap) -> bool {
    true
}

fn approved(model: &FakeModel) -> Sampling {
    Sampling::new(model.client()).approve_with(yes)
}

/// A request with a question, and these fields.
fn question(fields: Value) -> Value {
    let block = json!({"type": "text", "text": "Test question"});
    let mut request = json!({"messages": [{"role": "user", "content": block}], "maxTokens": 100});
    request.as_object_mut().unwrap().extend(object(fields));
    request
}

/// A server that is connected to a program with this setting.
async fn connected(sampling: Option<Sampling>) -> FakeServer {
    let fake = FakeServer::new();
    let mut builder = fake.builder();
    if let Some(sampling) = sampling {
        builder = builder.sampling(sampling);
    }
    // The connection stays open while `fake` lives: the host has all that it needs.
    builder
        .build()
        .unwrap()
        .connect(&Values::new())
        .await
        .unwrap();
    fake
}

#[track_caller]
fn refused(result: Result<JsonMap, McpError>) -> (i64, String) {
    match result {
        Err(McpError::Rpc { code, message, .. }) => (code, message),
        other => panic!("not refused: {other:?}"),
    }
}

/// The options that the model gets for a request with these fields.
async fn options(fields: Value) -> ChatOptions {
    let model = FakeModel::text("response");
    let fake = connected(Some(approved(&model))).await;
    let answer = fake.sample(question(fields)).await.unwrap();
    assert_eq!(
        answer["content"],
        json!({"type": "text", "text": "response"})
    );
    model.last().options
}

#[tokio::test]
async fn test_mcp_tool_sampling_callback_no_client() {
    let (code, text) = refused(connected(None).await.sample(question(json!({}))).await);
    assert_eq!(code, INTERNAL_ERROR);
    assert!(text.contains("No chat client available"), "{text}");
}

#[tokio::test]
async fn test_mcp_tool_warns_when_sampling_options_are_ignored_for_caller_owned_connection() {
    let (recorder, _guard) = Recorder::start();
    let model = FakeModel::text("no");
    let builder = FakeServer::new().over_given_link();
    builder.sampling(approved(&model)).build().unwrap();
    let warnings = recorder.warnings();
    let expected = "sampling options are ignored for a caller-owned connection";
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].contains(expected), "{warnings:?}");
}

#[tokio::test]
async fn test_mcp_tool_sampling_callback_denies_by_default() {
    let model = FakeModel::text("no");
    let fake = connected(Some(Sampling::new(model.client()))).await;
    let (code, text) = refused(fake.sample(question(json!({}))).await);
    assert_eq!(code, INVALID_REQUEST);
    assert!(
        text.contains("denied") && text.contains("sampling_approval_callback"),
        "{text}"
    );
    assert!(model.requests().is_empty());
}

#[tokio::test]
async fn test_mcp_tool_sampling_callback_denied_by_callback() {
    let model = FakeModel::text("no");
    let sampling = Sampling::new(model.client()).approve_with(|_: &JsonMap| false);
    let fake = connected(Some(sampling)).await;
    let (code, text) = refused(fake.sample(question(json!({}))).await);
    assert_eq!(code, INVALID_REQUEST);
    assert!(
        text.contains("denied by the 'sampling_approval_callback'"),
        "{text}"
    );
    assert!(model.requests().is_empty());
}

struct Fails;

impl SamplingApproval for Fails {
    fn approve<'a>(&'a self, _request: &'a JsonMap) -> BoxFuture<'a, Result<bool>> {
        Box::pin(async { Err(Error::new(ErrorKind::Other, "approval error")) })
    }
}

#[tokio::test]
async fn test_mcp_tool_sampling_callback_callback_exception_denies() {
    let model = FakeModel::text("no");
    let fake = connected(Some(Sampling::new(model.client()).approve_with(Fails))).await;
    let (code, _) = refused(fake.sample(question(json!({}))).await);
    assert_eq!(code, INVALID_REQUEST);
    assert!(model.requests().is_empty());
}

struct LaterYes;

impl SamplingApproval for LaterYes {
    fn approve<'a>(&'a self, _request: &'a JsonMap) -> BoxFuture<'a, Result<bool>> {
        Box::pin(async {
            tokio::task::yield_now().await;
            Ok(true)
        })
    }
}

#[tokio::test]
async fn test_mcp_tool_sampling_callback_async_approval() {
    let model = FakeModel::text("ok");
    let fake = connected(Some(Sampling::new(model.client()).approve_with(LaterYes))).await;
    let answer = fake.sample(question(json!({}))).await.unwrap();
    assert_eq!(answer["content"]["text"], "ok");
    assert_eq!(model.requests().len(), 1);
}

async fn tokens_with_limit_512(asked: u32) -> Option<u32> {
    let model = FakeModel::text("ok");
    let sampling = approved(&model).max_tokens(NonZeroU32::new(512));
    let fake = connected(Some(sampling)).await;
    fake.sample(question(json!({"maxTokens": asked})))
        .await
        .unwrap();
    model.last().options.max_tokens
}

#[tokio::test]
async fn test_mcp_tool_sampling_callback_clamps_max_tokens() {
    assert_eq!(tokens_with_limit_512(1_000_000).await, Some(512));
}

#[tokio::test]
async fn test_mcp_tool_sampling_callback_does_not_clamp_under_cap() {
    assert_eq!(tokens_with_limit_512(100).await, Some(100));
}

#[tokio::test]
async fn test_mcp_tool_sampling_callback_rate_limited() {
    let model = FakeModel::text("ok");
    let fake = FakeServer::new();
    let sampling = approved(&model).max_requests(NonZeroU32::new(2));
    let server = fake.builder().sampling(sampling).build().unwrap();
    let values = Values::new();
    server.connect(&values).await.unwrap();
    for _ in 0..2 {
        fake.sample(question(json!({}))).await.unwrap();
    }
    let (code, text) = refused(fake.sample(question(json!({}))).await);
    assert_eq!(code, INVALID_REQUEST);
    assert!(text.to_lowercase().contains("rate limit"), "{text}");
    assert_eq!(model.requests().len(), 2);
    // A new connection counts from the start.
    server.close().await;
    server.connect(&values).await.unwrap();
    fake.sample(question(json!({}))).await.unwrap();
}

#[tokio::test]
async fn test_mcp_tool_sampling_callback_chat_client_exception() {
    let model = FakeModel::failing(Error::new(ErrorKind::Other, "Chat client error"));
    let fake = connected(Some(approved(&model))).await;
    let (code, text) = refused(fake.sample(question(json!({}))).await);
    assert_eq!(code, INTERNAL_ERROR);
    assert!(
        text.contains("Failed to get chat message content"),
        "{text}"
    );
}

#[tokio::test]
async fn test_mcp_tool_sampling_callback_no_valid_content() {
    let json = Content::uri(
        "data:application/json;base64,e30K",
        Some("application/json"),
    )
    .unwrap();
    let model = FakeModel::new(vec![json]);
    let fake = connected(Some(approved(&model))).await;
    let (code, text) = refused(fake.sample(question(json!({}))).await);
    assert_eq!(code, INTERNAL_ERROR);
    assert!(
        text.contains("Failed to get right content types from the response."),
        "{text}"
    );
    assert_eq!(model.requests().len(), 1);
    let expected = ChatOptions {
        max_tokens: Some(100),
        ..ChatOptions::default()
    };
    assert_eq!(
        format!("{:?}", model.last().options),
        format!("{expected:?}")
    );
}

#[tokio::test]
async fn test_mcp_tool_sampling_callback_no_response_and_successful_message_creation() {
    let nothing = FakeModel::with_response(ChatResponse::default());
    let fake = connected(Some(approved(&nothing))).await;
    let (_, text) = refused(fake.sample(question(json!({}))).await);
    assert_eq!(text, "Failed to get chat message content.");

    let fake = connected(Some(approved(&FakeModel::text("Hello")))).await;
    let answer = fake.sample(question(json!({}))).await.unwrap();
    assert_eq!(answer["role"], "assistant");
    assert_eq!(answer["model"], "test-model");
    assert_eq!(answer["content"], json!({"type": "text", "text": "Hello"}));
}

#[tokio::test]
async fn test_mcp_tool_sampling_callback_returns_tool_use_results() {
    let call = |id: &str, name: &str, arguments: &str| {
        let call = Content::function_call(id, name, arguments);
        Message::new(Role::ASSISTANT, vec![call])
    };
    let response = ChatResponse {
        messages: vec![
            call("call-1", "Answer", r#"{"answer": "hello"}"#),
            call("call-2", "Citations", r#"{"sources": ["docs"]}"#),
        ],
        model: Some("test-model".into()),
        finish_reason: Some(FinishReason::TOOL_CALLS),
        ..ChatResponse::default()
    };
    let fake = connected(Some(approved(&FakeModel::with_response(response)))).await;
    let tools = ["Answer", "Citations"].map(|name| json!({"name": name, "inputSchema": {}}));
    let answer = fake
        .sample(question(json!({"tools": tools})))
        .await
        .unwrap();
    assert_eq!(answer["role"], "assistant");
    assert_eq!(answer["model"], "test-model");
    assert_eq!(answer["stopReason"], "toolUse");
    let block = |id: &str, name: &str, input: Value| json!({"type": "tool_use", "id": id, "name": name, "input": input});
    let expected = json!([
        block("call-1", "Answer", json!({"answer": "hello"})),
        block("call-2", "Citations", json!({"sources": ["docs"]})),
    ]);
    assert_eq!(answer["content"], expected);
}

#[tokio::test]
async fn test_mcp_tool_logging_callback_logs_at_requested_level() {
    let (recorder, _guard) = Recorder::start();
    let fake = FakeServer::new();
    // The server can write anything into a line, so the text needs the word of the program.
    let server = fake.builder().traces_sensitive_data(true).build().unwrap();
    server.connect(&Values::new()).await.unwrap();
    for (level, expected) in [("warning", Level::WARN), ("debug", Level::DEBUG)] {
        let data = json!(format!("be careful with {level}"));
        fake.tell(Notice::Log {
            level: level.into(),
            data,
        });
        let lines = recorder.lines(expected);
        let text = format!("be careful with {level}");
        assert_eq!(
            lines.iter().filter(|line| line.contains(&text)).count(),
            1,
            "{lines:?}"
        );
    }
}

#[tokio::test]
async fn test_mcp_tool_sampling_callback_forwards_system_prompt() {
    let options = options(json!({"systemPrompt": "You are a helpful assistant"})).await;
    let expected = Instructions::from("You are a helpful assistant");
    assert_eq!(options.instructions, Some(expected));
}

#[tokio::test]
async fn test_mcp_tool_sampling_callback_forwards_tools() {
    let schema = json!({"type": "object", "properties": {"city": {"type": "string"}}});
    let tool = json!({"name": "get_weather", "description": "Get weather", "inputSchema": schema});
    let options = options(json!({"tools": [tool]})).await;
    assert_eq!(options.tools.len(), 1);
    let spec = options.tools[0].spec();
    assert_eq!(spec.name, "get_weather");
    assert_eq!(spec.description, "Get weather");
    assert_eq!(*spec.parameters, schema);
}

#[tokio::test]
async fn test_mcp_tool_sampling_callback_forwards_tool_choice() {
    let options = options(json!({"toolChoice": {"mode": "required"}})).await;
    assert_eq!(options.tool_choice, Some(ToolChoice::REQUIRED));
}

#[tokio::test]
async fn test_mcp_tool_sampling_callback_forwards_empty_system_prompt() {
    let options = options(json!({"systemPrompt": ""})).await;
    assert_eq!(options.instructions, Some(Instructions::from("")));
}

#[tokio::test]
async fn test_mcp_tool_sampling_callback_forwards_empty_tools_list() {
    assert!(options(json!({"tools": []})).await.tools.is_empty());
}

#[tokio::test]
async fn test_mcp_tool_sampling_callback_forwards_generation_params_in_options() {
    let fields = json!({"temperature": 0.7, "maxTokens": 256, "stopSequences": ["STOP"]});
    let options = options(fields).await;
    assert_eq!(options.temperature, Some(0.7));
    assert_eq!(options.max_tokens, Some(256));
    assert_eq!(options.stop, Some(vec!["STOP".to_owned()]));
}

#[tokio::test]
async fn test_mcp_tool_sampling_callback_omits_temperature_when_none() {
    let options = options(json!({})).await;
    assert_eq!(options.temperature, None);
    assert_eq!(options.max_tokens, Some(100));
    assert_eq!(options.stop, None);
}

#[tokio::test]
async fn test_mcp_tool_sampling_callback_always_passes_max_tokens() {
    assert_eq!(
        options(json!({"maxTokens": 200})).await.max_tokens,
        Some(200)
    );
}

#[tokio::test]
async fn test_connect_sampling_capabilities_with_client() {
    let model = FakeModel::text("ok");
    let fake = connected(Some(Sampling::new(model.client()))).await;
    assert!(fake.setup().offers_sampling);
}

#[tokio::test]
async fn test_connect_no_sampling_capabilities_without_client() {
    assert!(!connected(None).await.setup().offers_sampling);
}

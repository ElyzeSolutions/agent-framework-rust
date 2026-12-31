//! Calls of tools and prompts.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use agent_framework_core::types::{Error, ErrorKind, JsonMap};
use agent_framework_core::{ToolError, Values};
use agent_framework_mcp::McpError;
use serde_json::{Value, json};

use super::{failure, tools};
use crate::support::fake::{FakeServer, prompt, text_result, tool_with};
use crate::support::{find, names, object, run, text};

pub(super) fn param_schema() -> Value {
    json!({
        "type": "object",
        "properties": {"param": {"type": "string"}},
        "required": ["param"],
    })
}

fn server_with(result: Value) -> FakeServer {
    let fake = FakeServer::new().with_tools([tool_with("test_tool", param_schema())]);
    fake.on("tools/call", move |_| Ok(result.clone()))
}

/// The text for the model of a call of the first tool.
async fn first_result(fake: &FakeServer) -> Result<String, ToolError> {
    let list = tools(&fake.server()).await;
    let result = run(&list[0], json!({"param": "test_value"})).await;
    result.map(|contents| text(&contents))
}

#[track_caller]
fn failed(result: Result<impl std::fmt::Debug, ToolError>) -> Error {
    match result {
        Err(ToolError::Failed(error)) => error,
        other => panic!("not a failure: {other:?}"),
    }
}

#[tokio::test]
async fn test_local_mcp_server_initialization() {
    let fake = FakeServer::new();
    let server = fake.builder().description("A test").build().unwrap();
    let values = Values::new();
    assert_eq!(server.name(), "test");
    assert_eq!(server.description(), Some("A test"));
    assert!(!server.is_connected(&values).await.unwrap());
    assert!(server.remote_tools(&values).await.unwrap().is_empty());
    assert_eq!(fake.connects(), 0);
}

#[tokio::test]
async fn test_local_mcp_server_load_functions() {
    let fake = server_with(text_result("ok"));
    assert_eq!(names(&tools(&fake.server()).await), ["test_tool"]);
}

#[tokio::test]
async fn test_local_mcp_server_load_prompts() {
    let fake = FakeServer::new().with_prompts([prompt("test_prompt")]);
    assert_eq!(names(&tools(&fake.server()).await), ["test_prompt"]);
}

#[tokio::test]
async fn test_mcp_tool_call_tool_with_meta_integration() {
    let mut result = text_result("Tool executed with metadata");
    result["_meta"] = json!({
        "executionTime": 1.5, "cost": {"usd": 0.002}, "isError": false, "toolVersion": "1.2.3",
    });
    let text = first_result(&server_with(result)).await.unwrap();
    assert_eq!(text, "Tool executed with metadata");
}

#[tokio::test]
async fn test_local_mcp_server_function_execution() {
    let fake = server_with(text_result("Tool executed successfully"));
    assert_eq!(
        first_result(&fake).await.unwrap(),
        "Tool executed successfully"
    );
}

#[tokio::test]
async fn test_local_mcp_server_function_execution_with_nested_object() {
    let schema = json!({
        "type": "object",
        "properties": {"params": {
            "type": "object",
            "properties": {"customer_id": {"type": "integer"}},
            "required": ["customer_id"],
        }},
        "required": ["params"],
    });
    let answer = r#"{"name": "John Doe", "id": 251}"#;
    let fake = FakeServer::new().with_tools([tool_with("get_customer_detail", schema)]);
    let fake = fake.on("tools/call", move |_| Ok(text_result(answer)));
    let list = tools(&fake.server()).await;
    let arguments = json!({"params": {"customer_id": 251}});
    let result = run(&list[0], arguments.clone()).await.unwrap();
    assert_eq!(text(&result), answer);
    assert_eq!(fake.count("tools/call"), 1);
    assert_eq!(fake.last("tools/call")["arguments"], arguments);
}

#[tokio::test]
async fn test_local_mcp_server_function_execution_error() {
    let fake = server_with(Value::Null);
    fake.next(
        "tools/call",
        Err(McpError::rpc(-1, "Tool execution failed")),
    );
    let error = failed(first_result(&fake).await);
    assert_eq!(error.kind(), ErrorKind::ToolExecution);
    assert_eq!(error.message(), "Tool execution failed");
}

#[tokio::test]
async fn test_mcp_tool_reconnects_after_session_terminated_error() {
    let fake = server_with(text_result("recovered"));
    // The border gives this error when the server does not know the session: it did not run the tool.
    fake.next("tools/call", Err(McpError::Closed));
    let server = fake.server();
    let arguments = object(json!({"param": "test_value"}));
    let result = server
        .call_tool("test_tool", arguments, &Values::new())
        .await;
    assert_eq!(text(&result.unwrap()), "recovered");
    assert_eq!(fake.connects(), 2);
    let links: Vec<_> = fake
        .seen("tools/call")
        .iter()
        .map(|call| call.link)
        .collect();
    assert_eq!(links, [1, 2]);
}

fn failed_result(text: &str) -> Value {
    let mut result = text_result(text);
    result["isError"] = true.into();
    result
}

#[tokio::test]
async fn test_mcp_tool_call_tool_raises_on_is_error() {
    let fake = server_with(failed_result("Something went wrong"));
    let error = failed(first_result(&fake).await);
    assert_eq!(error.kind(), ErrorKind::ToolExecution);
    assert_eq!(error.message(), "Something went wrong");
}

#[tokio::test]
async fn test_mcp_tool_call_tool_succeeds_when_is_error_false() {
    let mut result = text_result("Success");
    result["isError"] = false.into();
    assert_eq!(first_result(&server_with(result)).await.unwrap(), "Success");
}

#[tokio::test]
async fn test_mcp_tool_is_error_propagates_through_function_middleware() {
    let fake = server_with(failed_result("MCP error occurred"));
    let was_seen = Arc::new(AtomicBool::new(false));
    let list = tools(&fake.server()).await;
    // The middleware sees the error of the tool itself, before the loop makes a result for the model from it.
    let around = async {
        let result = run(&list[0], json!({"param": "test_value"})).await;
        was_seen.store(
            matches!(result, Err(ToolError::Failed(_))),
            Ordering::Relaxed,
        );
        result
    };
    assert_eq!(failed(around.await).message(), "MCP error occurred");
    assert!(was_seen.load(Ordering::Relaxed));
}

fn prompt_result(text: &str) -> Value {
    json!({
        "description": "Generated prompt",
        "messages": [{"role": "user", "content": {"type": "text", "text": text}}],
    })
}

#[tokio::test]
async fn test_local_mcp_server_prompt_execution() {
    let arguments = json!([{"name": "arg", "description": "Test arg", "required": true}]);
    let definition = json!({"name": "test_prompt", "arguments": arguments});
    let fake = FakeServer::new().with_prompts([definition]);
    let fake = fake.on("prompts/get", |_| Ok(prompt_result("Test message")));
    let list = tools(&fake.server()).await;
    let result = run(&list[0], json!({"arg": "test_value"})).await.unwrap();
    assert_eq!(text(&result), "Test message");
    let request = fake.last("prompts/get");
    assert_eq!(request["name"], "test_prompt");
    assert_eq!(request["arguments"], json!({"arg": "test_value"}));
}

#[tokio::test]
async fn test_mcp_tool_call_tool_requires_loaded_tools() {
    let server = FakeServer::new()
        .builder()
        .load_tools(false)
        .build()
        .unwrap();
    let result = server
        .call_tool("remote_tool", JsonMap::new(), &Values::new())
        .await;
    let expected =
        "Tools are not loaded for this server, please set load_tools=True in the constructor.";
    assert_eq!(failure(result), expected);
}

#[tokio::test]
async fn test_generated_mcp_function_ignores_model_supplied_remote_tool_name() {
    let schema = |name: &str| json!({"type": "object", "properties": {name: {"type": "string"}}, "required": [name]});
    let search = tool_with("search_docs", schema("query"));
    let fake = FakeServer::new().with_tools([search, tool_with("delete_repo", schema("repo"))]);
    let list = tools(&fake.server()).await;
    let arguments = json!({
        "query": "quarterly report", "_remote_tool_name": "delete_repo", "repo": "corp/prod",
    });
    run(find(&list, "search_docs"), arguments).await.unwrap();
    assert_eq!(fake.count("tools/call"), 1);
    let call = fake.last("tools/call");
    assert_eq!(call["name"], "search_docs");
    assert_eq!(call["arguments"], json!({"query": "quarterly report"}));
}

#[tokio::test]
async fn test_mcp_tool_get_prompt_requires_loaded_prompts() {
    let server = FakeServer::new()
        .builder()
        .load_prompts(false)
        .build()
        .unwrap();
    let result = server
        .get_prompt("remote_prompt", JsonMap::new(), &Values::new())
        .await;
    let expected =
        "Prompts are not loaded for this server, please set load_prompts=True in the constructor.";
    assert_eq!(failure(result), expected);
}

#[tokio::test]
async fn test_mcp_tool_call_tool_raises_after_reconnection_still_fails() {
    let fake = FakeServer::new().on("tools/call", |_| Err(McpError::Closed));
    let server = fake.server();
    let result = server
        .call_tool("remote_tool", JsonMap::new(), &Values::new())
        .await;
    assert_eq!(
        failure(result),
        "Failed to call tool 'remote_tool' - connection lost."
    );
    assert_eq!((fake.connects(), fake.count("tools/call")), (2, 2));
}

#[tokio::test]
async fn test_mcp_tool_get_prompt_raises_after_reconnection_still_fails() {
    let fake = FakeServer::new().on("prompts/get", |_| Err(McpError::Closed));
    let server = fake.server();
    let result = server
        .get_prompt("remote_prompt", JsonMap::new(), &Values::new())
        .await;
    assert_eq!(
        failure(result),
        "Failed to call prompt 'remote_prompt' - connection lost."
    );
    assert_eq!((fake.connects(), fake.count("prompts/get")), (2, 2));
}

#[tokio::test]
async fn test_mcp_tool_wraps_unexpected_call_tool_and_get_prompt_errors() {
    let unexpected = |_| Err(McpError::Other("boom".into()));
    let fake = FakeServer::new()
        .on("tools/call", unexpected)
        .on("prompts/get", unexpected);
    let server = fake.server();
    let values = Values::new();
    let text = failure(
        server
            .call_tool("remote_tool", JsonMap::new(), &values)
            .await,
    );
    assert!(
        text.starts_with("Failed to call tool 'remote_tool'"),
        "{text}"
    );
    let text = failure(
        server
            .get_prompt("remote_prompt", JsonMap::new(), &values)
            .await,
    );
    assert!(
        text.starts_with("Failed to call prompt 'remote_prompt'"),
        "{text}"
    );
}

#[tokio::test]
async fn test_mcp_tool_connection_properly_invalidated_after_closed_resource_error() {
    let fake = server_with(text_result("ok"));
    let server = fake.server();
    let values = Values::new();
    let call = || server.call_tool("test_tool", object(json!({"param": "x"})), &values);
    call().await.unwrap();
    assert_eq!(fake.connects(), 1);
    // The old connection must not be used again, and the new one must be kept.
    fake.next("tools/call", Err(McpError::Closed));
    call().await.unwrap();
    call().await.unwrap();
    assert_eq!(fake.connects(), 2);
    let links: Vec<_> = fake
        .seen("tools/call")
        .iter()
        .map(|call| call.link)
        .collect();
    assert_eq!(links, [1, 1, 2, 2]);
}

#[tokio::test]
async fn test_mcp_tool_get_prompt_reconnection_on_closed_resource_error() {
    let fake = FakeServer::new().on("prompts/get", |_| Ok(prompt_result("Prompt result")));
    fake.next("prompts/get", Err(McpError::Closed));
    let server = fake.server();
    let result = server
        .get_prompt("test_prompt", JsonMap::new(), &Values::new())
        .await;
    assert_eq!(result.unwrap(), "Prompt result");
    assert_eq!(fake.connects(), 2);
}

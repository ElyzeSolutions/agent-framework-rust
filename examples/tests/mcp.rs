use agent_framework_core::types::Content;
use agent_framework_testkit::{FakeClient, answer, in_time, results, say};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use serde_json::{Value, json};
use tokio::net::TcpListener;

use super::*;

/// A small MCP server with one tool.
async fn serve(Json(request): Json<Value>) -> Response {
    let result = match request["method"].as_str().unwrap_or_default() {
        "initialize" => json!({
            "protocolVersion": "2025-11-25",
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "docs", "version": "1"},
        }),
        "tools/list" => json!({"tools": [{
            "name": "search",
            "description": "Searches the documentation.",
            "inputSchema": {"type": "object", "properties": {"query": {"type": "string"}}},
        }]}),
        "tools/call" => {
            let query = &request["params"]["arguments"]["query"];
            json!({"content": [{"type": "text", "text": format!("Found: {query}")}]})
        }
        method if method.starts_with("notifications/") => {
            return StatusCode::ACCEPTED.into_response();
        }
        _ => {
            let error = json!({"code": -32601, "message": "Method not found"});
            return Json(json!({"jsonrpc": "2.0", "id": request["id"], "error": error}))
                .into_response();
        }
    };
    Json(json!({"jsonrpc": "2.0", "id": request["id"], "result": result})).into_response()
}

#[tokio::test]
async fn the_agent_calls_a_tool_of_the_server() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/mcp", listener.local_addr().unwrap());
    let router = Router::new().route("/mcp", post(serve));
    let server = tokio::spawn(async move { axum::serve(listener, router).await });

    let call = Content::function_call("1", "search", r#"{"query": "storage"}"#);
    let model = FakeClient::new([answer(vec![call]), say("Use az storage account create.")]);
    let text = in_time(ask(Arc::new(model.clone()), &url)).await.unwrap();
    assert_eq!(text, "Use az storage account create.");
    let last = &model.requests()[1];
    assert_eq!(
        results(last.messages.visible()),
        [("1", "Found: \"storage\"")]
    );
    server.abort();
}

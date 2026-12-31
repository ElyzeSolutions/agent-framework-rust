//! Texts, images, files and calls in one or more turns.

mod files;
mod later;

use agent_framework_core::types::{Content, Message};
use serde_json::{Value, json};

use crate::support::convert::assert_message;
use crate::support::{Caller, call, host, input_of, parse, says, user};

fn image(url: &str) -> Value {
    json!({"type": "input_image", "image_url": url})
}

fn words(text: &str) -> Value {
    json!({"type": "input_text", "text": text})
}

/// A call, its result, and what the agent says about it.
fn worked(name: &str, arguments: Value, result: &str, text: &str) -> Vec<Message> {
    vec![
        crate::support::cites::assistant(vec![call("call_1", name, arguments)]),
        Message::tool(vec![Content::function_result("call_1", result)]),
        Message::assistant(text),
    ]
}

/// Sends one message and checks what the agent gets.
async fn assert_heard(parts: Value, contents: Value) {
    let agent = says("Got it!");
    let body = json!({"model": "test-model", "input": [user(parts)]});
    Caller::local(host(&agent)).send(body).await.complete();
    let input = input_of(&agent, 0);
    assert_eq!(input.len(), 1);
    assert_message(&input[0], "user", &contents);
}

#[tokio::test]
async fn test_text_and_image_input_single_turn() {
    let url = "https://example.com/cat.jpg";
    let expected = json!([
        {"type": "text", "text": "Describe this animal"},
        {"type": "uri", "uri": url},
    ]);
    let parts = json!([words("Describe this animal"), image(url)]);
    assert_heard(parts, expected).await;
}

#[tokio::test]
async fn test_mixed_text_and_image_input() {
    let url = "https://example.com/photo.jpg";
    let expected = json!([
        {"type": "text", "text": "What's in this image?"},
        {"type": "uri", "uri": url},
    ]);
    let parts = json!([words("What's in this image?"), image(url)]);
    assert_heard(parts, expected).await;
}

#[tokio::test]
async fn test_input_with_hosted_file_image() {
    let parts = json!([
        words("Analyze this image"),
        {"type": "input_image", "file_id": "file-abc123"},
    ]);
    let expected = json!([
        {"type": "text", "text": "Analyze this image"},
        {"type": "hosted_file", "file_id": "file-abc123"},
    ]);
    assert_heard(parts, expected).await;
}

#[tokio::test]
async fn test_function_call_items_in_input() {
    let agent = says("Weather is sunny!");
    let input = json!([
        user(json!("What's the weather?")),
        {
            "type": "function_call", "id": "fc-1", "call_id": "call_1", "name": "get_weather",
            "arguments": "{\"city\": \"NYC\"}", "status": "completed",
        },
        {"type": "function_call_output", "call_id": "call_1", "output": "sunny, 72F"},
    ]);
    let reply = Caller::local(parse(host(&agent)))
        .send(json!({"input": input}))
        .await;
    reply.complete();
    let input = input_of(&agent, 0);
    assert_eq!(input.len(), 3);
    assert_message(&input[0], "user", &json!([{"type": "text"}]));
    let expected = json!([{"type": "function_call", "name": "get_weather"}]);
    assert_message(&input[1], "assistant", &expected);
    let expected = json!([{"type": "function_result", "result": "sunny, 72F"}]);
    assert_message(&input[2], "tool", &expected);
}

#[tokio::test]
async fn test_text_with_mcp_call_items() {
    let agent = says("MCP result received");
    let input = json!([
        user(json!("Search using MCP")),
        {
            "type": "mcp_call", "id": "mcp-1", "server_label": "my_server", "name": "search",
            "arguments": "{\"query\": \"test\"}",
        },
    ]);
    let reply = Caller::local(parse(host(&agent)))
        .send(json!({"input": input}))
        .await;
    reply.complete();
    let input = input_of(&agent, 0);
    assert_eq!(input.len(), 2);
    let expected = json!([{"type": "text", "text": "Search using MCP"}]);
    assert_message(&input[0], "user", &expected);
    let expected = json!([
        {"type": "mcp_server_tool_call", "server_name": "my_server", "tool_name": "search"},
    ]);
    assert_message(&input[1], "assistant", &expected);
}

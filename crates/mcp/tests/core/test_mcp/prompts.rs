//! Prompts of a server.

use agent_framework_core::{Session, Values};
use agent_framework_mcp::{McpError, OnDemand, prompt_text};
use serde_json::{Value, json};

use super::{failure, reload, remote, tools};
use crate::support::fake::{FakeServer, prompt, tool};
use crate::support::{context, find, names, object, run_with};

fn described(name: &str, description: &str) -> Value {
    json!({"name": name, "description": description})
}

fn with_topic(name: &str, description: &str) -> Value {
    let arguments = json!([{"name": "topic", "required": true}]);
    json!({"name": name, "description": description, "arguments": arguments})
}

#[tokio::test]
async fn test_load_prompts_with_tool_name_prefix() {
    let fake = FakeServer::new().with_prompts([with_topic("summarize docs", "Summarize docs")]);
    let server = fake.builder().tool_name_prefix("docs").build().unwrap();
    assert_eq!(names(&tools(&server).await), ["docs_summarize-docs"]);
}

#[tokio::test]
async fn test_load_prompts_refresh_replaces_prompt_catalog() {
    let fake = FakeServer::new().with_tools([tool("search")]);
    let first = [("keep", "Keep"), ("removed", "Removed"), ("changed", "Old")];
    fake.set_prompts(first.map(|(name, text)| described(name, text)));
    let server = fake.server();
    let before = tools(&server).await;

    let pages = vec![
        vec![described("keep", "Keep")],
        vec![with_topic("changed", "New")],
    ];
    fake.set_pages("prompts/list", pages);
    let after = reload(&server).await.unwrap();

    assert_eq!(names(&after), ["search", "keep", "changed"]);
    assert!(find(&after, "search").is_same(find(&before, "search")));
    assert!(find(&after, "keep").is_same(find(&before, "keep")));
    let changed = find(&after, "changed").spec();
    assert_eq!(changed.description, "New");
    assert_eq!(changed.parameters["required"], json!(["topic"]));
}

/// Loads a prompt on demand, changes the list, and gives what the next run of the session starts with.
async fn after_change(first: Value, second: Value) -> Vec<String> {
    let fake = FakeServer::new().with_prompts([first.clone()]);
    let server = fake.builder().on_demand(OnDemand::new()).build().unwrap();
    let (session, values) = (Session::new(), Values::new());
    let list = server.tools(&values, Some(&session)).await.unwrap();
    let name = remote(&server).await[0].local_name().to_owned();
    let context = context(Values::new(), &session);
    run_with(find(&list, "load_tool"), json!({"tool": name}), context)
        .await
        .unwrap();
    let list = server.tools(&values, Some(&session)).await.unwrap();
    assert_eq!(names(&list)[3..], [name]);
    fake.set_prompts([second]);
    server.reload(&values).await.unwrap();
    let list = server.tools(&values, Some(&session)).await.unwrap();
    list[3..]
        .iter()
        .map(|tool| tool.spec().description.clone())
        .collect()
}

#[tokio::test]
async fn test_load_prompts_refresh_forgets_progressive_state_on_normalized_name_collision() {
    let loaded = after_change(described("a/b", "Same"), described("a-b", "Same")).await;
    assert!(loaded.is_empty());
}

#[tokio::test]
async fn test_load_prompts_refresh_keeps_progressive_state_when_metadata_changes() {
    let loaded = after_change(described("summary", "Old"), with_topic("summary", "New")).await;
    assert_eq!(loaded, ["New"]);
}

#[tokio::test]
async fn test_load_prompts_empty_snapshot_clears_prompts() {
    let fake = FakeServer::new()
        .with_tools([tool("search")])
        .with_prompts([prompt("summary")]);
    let server = fake.server();
    assert_eq!(tools(&server).await.len(), 2);
    fake.set_prompts([]);
    assert_eq!(names(&reload(&server).await.unwrap()), ["search"]);
}

#[tokio::test]
async fn test_load_prompts_failed_pagination_keeps_previous_catalog() {
    let fake = FakeServer::new().with_prompts([prompt("first"), prompt("second")]);
    let server = fake.server();
    let before = tools(&server).await;
    fake.next(
        "prompts/list",
        Ok(json!({"prompts": [prompt("first")], "nextCursor": "second"})),
    );
    fake.next("prompts/list", Err(McpError::rpc(-32603, "boom")));
    let error = server.reload(&Values::new()).await.unwrap_err();
    let cause: &McpError = error.downcast_ref().unwrap();
    assert_eq!(*cause, McpError::rpc(-32603, "boom"));
    failure(Err::<(), _>(error));
    let after = tools(&server).await;
    assert_eq!(names(&after), ["first", "second"]);
    assert!(after.iter().zip(&before).all(|(new, old)| new.is_same(old)));
}

#[test]
fn test_mcp_tool_str_and_parse_prompt_result_rich_content() {
    let message = |role: &str, content: Value| json!({"role": role, "content": content});
    let prompt = json!({"messages": [
        message("user", json!({"type": "text", "text": "Hello"})),
        message("assistant", json!({"type": "image", "data": "eHl6", "mimeType": "image/png"})),
        message("assistant", json!({"type": "audio", "data": "YXVkaW8=", "mimeType": "audio/wav"})),
        message("assistant", json!({"type": "resource", "resource": {
            "uri": "file://prompt.txt", "mimeType": "text/plain", "text": "Embedded prompt",
        }})),
        message("assistant", json!({"type": "resource", "resource": {
            "uri": "file://prompt.bin", "mimeType": "application/pdf", "blob": "ZGF0YQ==",
        }})),
        message("assistant", json!({
            "type": "resource_link", "name": "prompt-guide", "uri": "https://example.test/prompt-guide",
            "description": "Prompt guide", "mimeType": "text/markdown",
        })),
    ]});
    let parsed: Vec<String> = serde_json::from_str(&prompt_text(&object(prompt))).unwrap();
    let json_at = |index: usize| serde_json::from_str::<Value>(&parsed[index]).unwrap();

    assert_eq!(parsed[0], "Hello");
    assert_eq!(
        json_at(1),
        json!({"type": "image", "data": "eHl6", "mimeType": "image/png"})
    );
    assert_eq!(
        json_at(2),
        json!({"type": "audio", "data": "YXVkaW8=", "mimeType": "audio/wav"})
    );
    assert_eq!(parsed[3], "Embedded prompt");
    assert_eq!(
        json_at(4),
        json!({"type": "blob", "data": "ZGF0YQ==", "mimeType": "application/pdf"})
    );
    let link = json!({
        "type": "resource_link", "name": "prompt-guide", "uri": "https://example.test/prompt-guide",
        "description": "Prompt guide", "mimeType": "text/markdown",
    });
    assert_eq!(json_at(5), link);

    let server = format!("{:?}", FakeServer::new().server());
    assert!(
        server.contains("McpServer") && server.contains("test"),
        "{server}"
    );
}

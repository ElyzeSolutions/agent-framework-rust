//! `Mem0ClientTests.cs`. The paths and the bodies are the ones of the Python version: it uses a newer interface of Mem0.

use agent_framework_core::Values;
use agent_framework_core::types::{ErrorKind, JsonMap, Message, Result};
use agent_framework_mem0::{Mem0Client, Mem0Service, MemoryScope};
use agent_framework_testkit::{FakeTransport, HttpReply};
use http::StatusCode;
use serde_json::json;

fn client(service: &FakeTransport) -> Mem0Client {
    Mem0Client::new(service.clone(), Mem0Service::Platform)
}

fn broken() -> FakeTransport {
    FakeTransport::new().reply(HttpReply::status(StatusCode::INTERNAL_SERVER_ERROR, ""))
}

fn all_ids() -> MemoryScope {
    MemoryScope::user("alice&app_id=other")
        .with_application("myapp")
        .with_agent("myagent")
        .with_thread("mythread")
}

async fn clear(service: &FakeTransport, scope: MemoryScope) -> Result<()> {
    client(service).clear(&scope, &Values::new()).await
}

async fn search(service: &FakeTransport, scope: MemoryScope, query: &str) -> Result<Vec<String>> {
    let found = client(service)
        .search(query, &scope.filters(), &Values::new())
        .await?;
    Ok(found
        .iter()
        .filter_map(|memory| memory.text().map(str::to_owned))
        .collect())
}

async fn add(service: &FakeTransport, scope: MemoryScope) -> Result<()> {
    let messages = [Message::user("hello there")];
    client(service).add(&messages, &scope, &Values::new()).await
}

fn assert_no_ids(service: &FakeTransport, result: Result<()>) {
    let error = result.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.message().starts_with("At least one of"));
    assert!(service.sent().is_empty());
}

fn assert_status(result: Result<()>) {
    let error = result.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Integration);
    let status = error.detail::<StatusCode>();
    assert_eq!(status, Some(&StatusCode::INTERNAL_SERVER_ERROR));
}

#[tokio::test]
async fn clear_memory_async_builds_expected_query_string_for_plain_scope_values_async() {
    let service = FakeTransport::new();
    let scope = MemoryScope::user("alice").with_application("myapp");
    clear(&service, scope).await.unwrap();
    assert_eq!(
        service.paths(),
        ["DELETE v1/memories/?app_id=myapp&user_id=alice"]
    );
}

#[tokio::test]
async fn clear_memory_async_encodes_scope_values_containing_query_string_metacharacters_async() {
    let service = FakeTransport::new();
    let scope = MemoryScope::user("alice&app_id=other-tenant-app").with_application("myapp");
    clear(&service, scope).await.unwrap();
    let expected = "DELETE v1/memories/?app_id=myapp&user_id=alice%26app_id%3Dother-tenant-app";
    assert_eq!(service.paths(), [expected]);
}

#[tokio::test]
async fn clear_memory_async_encodes_all_four_scope_values_when_they_contain_reserved_characters_async()
 {
    let service = FakeTransport::new();
    let scope = MemoryScope::user("user=3")
        .with_application("app&x=1")
        .with_agent("agent=2")
        .with_thread("thread&y");
    clear(&service, scope).await.unwrap();
    let query = "app_id=app%26x%3D1&agent_id=agent%3D2&run_id=thread%26y&user_id=user%3D3";
    assert_eq!(service.paths(), [format!("DELETE v1/memories/?{query}")]);
}

#[tokio::test]
async fn clear_memory_async_throws_when_all_scope_values_blank_async() {
    let blank = MemoryScope::user("\t")
        .with_application("")
        .with_thread(" ");
    for scope in [MemoryScope::new(), blank] {
        let service = FakeTransport::new();
        let result = clear(&service, scope).await;
        assert_no_ids(&service, result);
    }
}

#[tokio::test]
async fn clear_memory_async_throws_when_server_returns_error_status_async() {
    assert_status(clear(&broken(), MemoryScope::user("alice")).await);
}

#[tokio::test]
async fn search_async_throws_when_all_scope_values_missing_async() {
    let service = FakeTransport::new();
    let result = search(&service, MemoryScope::new(), "query").await;
    assert_no_ids(&service, result.map(drop));
}

#[tokio::test]
async fn search_async_sends_scope_and_query_as_json_request_body_async() {
    let service = FakeTransport::new().reply(HttpReply::json(&json!([])));
    search(&service, all_ids(), "hello world").await.unwrap();
    assert_eq!(service.paths(), ["POST v3/memories/search/"]);
    let filters = json!({
        "app_id": "myapp", "agent_id": "myagent", "run_id": "mythread", "user_id": "alice&app_id=other",
    });
    let expected = json!({"query": "hello world", "filters": filters});
    assert_eq!(service.bodies(), [expected]);
}

#[tokio::test]
async fn search_async_returns_memory_strings_from_json_response_async() {
    let answer = json!([
        {"id": "1", "memory": "likes tea", "hash": "h1", "score": 0.9, "user_id": "alice"},
        {"id": "2", "memory": "likes coffee", "hash": "h2", "score": 0.8, "user_id": "alice"},
    ]);
    let service = FakeTransport::new().reply(HttpReply::json(&answer));
    let found = search(&service, MemoryScope::user("alice"), "beverages").await;
    assert_eq!(found.unwrap(), ["likes tea", "likes coffee"]);
}

#[tokio::test]
async fn search_async_when_response_is_json_null_returns_no_memories_async() {
    let service = FakeTransport::new().reply(HttpReply::json(&json!(null)));
    let found = search(&service, MemoryScope::user("alice"), "beverages").await;
    assert_eq!(found.unwrap(), Vec::<String>::new());
}

#[tokio::test]
async fn search_async_throws_when_server_returns_error_status_async() {
    let result = search(&broken(), MemoryScope::user("alice"), "query").await;
    assert_status(result.map(drop));
}

#[tokio::test]
async fn create_memory_async_throws_when_all_scope_values_missing_async() {
    let service = FakeTransport::new();
    let result = add(&service, MemoryScope::new()).await;
    assert_no_ids(&service, result);
}

#[tokio::test]
async fn create_memory_async_sends_scope_and_message_as_json_request_body_async() {
    let service = FakeTransport::new();
    add(&service, all_ids()).await.unwrap();
    assert_eq!(service.paths(), ["POST v3/memories/add/"]);
    let filters: JsonMap = all_ids().filters();
    let messages = json!([{"role": "user", "content": "hello there"}]);
    assert_eq!(
        service.bodies(),
        [json!({"messages": messages, "filters": filters})]
    );
    assert_eq!(
        service.sent()[0].headers["content-type"],
        "application/json"
    );
}

#[tokio::test]
async fn create_memory_async_throws_when_server_returns_error_status_async() {
    assert_status(add(&broken(), MemoryScope::user("alice")).await);
}

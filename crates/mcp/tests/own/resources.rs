//! The thin calls: lists of resources and of templates, and values for an argument.

use agent_framework_core::Values;
use agent_framework_core::types::JsonMap;
use agent_framework_mcp::{CompletionRequest, CompletionTarget, McpError, McpServer};
use serde_json::{Value, json};

use crate::support::fake::FakeServer;
use crate::support::http::speak;

/// Two pages of each list.
fn pages(params: &JsonMap, field: &str, key: &str) -> Value {
    match params.get("cursor").and_then(Value::as_str) {
        None => json!({field: [{key: "file:///a", "name": "a"}], "nextCursor": ""}),
        Some("") => json!({field: [{key: "file:///b", "name": "b"}]}),
        Some(other) => panic!("a wrong place: {other}"),
    }
}

fn answer(method: &str, params: &JsonMap) -> Value {
    match method {
        "resources/list" => pages(params, "resources", "uri"),
        "resources/templates/list" => pages(params, "resourceTemplates", "uriTemplate"),
        "completion/complete" => json!({
            "completion": {"values": ["python", "pytorch"], "total": 10, "hasMore": true},
        }),
        other => panic!("nobody asked for {other}"),
    }
}

fn fake() -> FakeServer {
    let fake = FakeServer::new()
        .on("resources/list", |params| {
            Ok(answer("resources/list", &params))
        })
        .on("resources/templates/list", |params| {
            Ok(answer("resources/templates/list", &params))
        });
    fake.change_facts(|facts| facts.resources = true);
    fake
}

fn names(list: &[JsonMap]) -> Vec<&str> {
    let names = list.iter().map(|item| item["name"].as_str().unwrap());
    names.collect()
}

fn language() -> CompletionRequest {
    let target = CompletionTarget::Prompt("review".into());
    CompletionRequest::new(target, "language", "py")
}

/// Over the SDK, with both protocols.
#[tokio::test]
async fn a_program_can_look_at_resources_and_ask_for_values() {
    for is_legacy in [false, true] {
        let capabilities = json!({"resources": {}, "completions": {}});
        let http = speak(is_legacy, capabilities, |request| {
            let params = request.body["params"].as_object().cloned();
            answer(request.rpc(), &params.unwrap_or_default())
        })
        .await;
        let server = McpServer::http("docs", http.url()).build().unwrap();
        let values = Values::new();
        let resources = server.list_resources(&values).await.unwrap();
        assert_eq!(names(&resources), ["a", "b"]);
        let templates = server.list_resource_templates(&values).await.unwrap();
        assert_eq!(names(&templates), ["a", "b"]);
        assert_eq!(templates[1]["uriTemplate"], "file:///b");

        let found = server.complete(&language(), &values).await.unwrap();
        assert_eq!(found.values, ["python", "pytorch"]);
        assert_eq!((found.total, found.has_more), (Some(10), true));
        let target = CompletionTarget::Resource("file:///{path}".into());
        let request = CompletionRequest::new(target, "path", "").with("drive", "c");
        server.complete(&request, &values).await.unwrap();
        server.close().await;

        let calls = http.calls("completion/complete");
        let part = |index: usize, name: &str| calls[index].body["params"][name].clone();
        assert_eq!(
            part(0, "ref"),
            json!({"type": "ref/prompt", "name": "review"})
        );
        assert_eq!(
            part(0, "argument"),
            json!({"name": "language", "value": "py"})
        );
        assert_eq!(part(0, "context"), Value::Null);
        assert_eq!(
            part(1, "ref"),
            json!({"type": "ref/resource", "uri": "file:///{path}"})
        );
        assert_eq!(part(1, "context"), json!({"arguments": {"drive": "c"}}));
    }
}

#[tokio::test]
async fn a_server_without_resources_is_not_asked() {
    let fake = FakeServer::new();
    let server = fake.server();
    let values = Values::new();
    assert!(server.list_resources(&values).await.unwrap().is_empty());
    assert!(
        server
            .list_resource_templates(&values)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(fake.methods().is_empty(), "{:?}", fake.methods());
}

/// A list without an end cannot fill the memory.
#[tokio::test]
async fn the_limits_of_the_lists_hold() {
    let fake = fake().on("resources/templates/list", |_| {
        Ok(json!({"resourceTemplates": [{"name": "a"}], "nextCursor": "again"}))
    });
    let server = fake.server();
    let error = server.list_resource_templates(&Values::new()).await;
    let error = error.unwrap_err();
    let text = error.message();
    assert!(
        text.contains("resource template discovery exceeded"),
        "{text}"
    );
}

#[tokio::test]
async fn a_completion_of_a_stranger_is_read_with_care() {
    let many: Vec<_> = (0..200).map(|number| number.to_string()).collect();
    for (result, count, has_more) in [
        (json!({}), 0, false),
        (json!({"completion": 5}), 0, false),
        (json!({"completion": {"values": "a"}}), 0, false),
        (json!({"completion": {"values": [1, "a", null]}}), 1, false),
        (json!({"completion": {"values": many}}), 100, true),
    ] {
        let fake = FakeServer::new().on("completion/complete", move |_| Ok(result.clone()));
        let found = fake.server().complete(&language(), &Values::new()).await;
        let found = found.unwrap();
        assert_eq!((found.values.len(), found.has_more), (count, has_more));
    }
    let fake = FakeServer::new().on("completion/complete", |_| {
        Err(McpError::rpc(-32601, "Method not found"))
    });
    let error = fake.server().complete(&language(), &Values::new()).await;
    assert_eq!(error.unwrap_err().message(), "Method not found");
}

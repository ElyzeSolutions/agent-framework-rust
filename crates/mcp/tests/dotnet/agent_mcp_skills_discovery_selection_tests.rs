//! Only a server that declares the extension is asked for skills. These tests speak HTTP, because the SDK reads the declaration.

use agent_framework_mcp::{McpServer, McpSkillCatalog};
use serde_json::{Value, json};

use crate::kit::{all, find, list};
use crate::support::http::{HttpServer, speak};

async fn server(capabilities: Value) -> (HttpServer, McpSkillCatalog) {
    let remote = speak(false, capabilities, |_| list([])).await;
    let server = McpServer::http("skills", remote.url()).build().unwrap();
    (remote, McpSkillCatalog::new(server))
}

fn declared(settings: Value) -> Value {
    json!({"resources": {}, "extensions": {"io.modelcontextprotocol/skills": settings}})
}

#[tokio::test]
async fn get_skills_async_absent_skills_key_returns_empty_without_requests_async() {
    for capabilities in [
        json!({}),
        json!({"extensions": null}),
        json!({"extensions": {}}),
        json!({"extensions": {"example.test/other": {}}}),
        json!({"extensions": {"IO.MODELCONTEXTPROTOCOL/SKILLS": {}}}),
    ] {
        let (remote, catalog) = server(capabilities).await;
        assert!(all(&catalog).await.is_empty());
        assert!(remote.calls("skills/list").is_empty());
        assert!(remote.calls("resources/read").is_empty());
    }
}

#[tokio::test]
async fn get_skills_async_present_skills_key_lists_skills_async() {
    for settings in [
        json!({}),
        json!({"directoryRead": true}),
        json!({"directoryRead": false}),
        json!({"futureSetting": {"nested": 42}}),
        json!({"directoryRead": null}),
        json!({"directoryRead": "true"}),
        json!({"directoryRead": 1}),
        json!({"directoryRead": []}),
        json!({"directoryRead": {}}),
    ] {
        let (remote, catalog) = server(declared(settings)).await;
        assert!(all(&catalog).await.is_empty());
        assert_eq!(remote.calls("skills/list").len(), 1);
        assert!(remote.calls("resources/read").is_empty());
    }
    // The settings of an extension are an object. The SDK refuses a server that sends something else, and .NET accepts it.
    for settings in [
        json!(null),
        json!(true),
        json!(false),
        json!(42),
        json!([]),
        json!("supported"),
    ] {
        let (remote, catalog) = server(declared(settings)).await;
        assert!(find(&catalog).await.is_err());
        assert!(remote.calls("skills/list").is_empty());
    }
}

#[tokio::test]
async fn get_skills_async_missing_resources_capability_lists_skills_async() {
    let extensions = json!({"extensions": {"io.modelcontextprotocol/skills": {}}});
    let (remote, catalog) = server(extensions).await;
    assert!(all(&catalog).await.is_empty());
    assert_eq!(remote.calls("skills/list").len(), 1);
}

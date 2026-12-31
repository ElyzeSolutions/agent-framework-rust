//! Skills with a `SKILL.md` of their own.

use std::sync::{Arc, Mutex};

use agent_framework_core::types::Content;
use agent_framework_mcp::{McpServer, McpSkillsSource};
use serde_json::{Value, json};

use super::support::{
    ARCHIVE, BOTH_MISSING, INDEX, SKILL, SKILL_MD, archive_entry, blob, index, names, one, read,
    read_text, reads, server, server_without, skill_entry, skills, skills_of, text,
};
use crate::support::fake::FakeServer;
use crate::support::http::{HttpServer, speak};

fn converter() -> FakeServer {
    server([
        (INDEX, index(json!([skill_entry()]))),
        (SKILL, text(SKILL_MD)),
    ])
}

/// The same over HTTP. `lifetime` is how long an answer stays good.
async fn http_converter(lifetime: u64) -> HttpServer {
    speak(false, json!({"resources": {}}), move |request| {
        let mut result = match request.body["params"]["uri"].as_str().unwrap() {
            INDEX => index(json!([skill_entry()])),
            _ => text(SKILL_MD),
        };
        result["ttlMs"] = lifetime.into();
        result["cacheScope"] = "private".into();
        result["resultType"] = "complete".into();
        result
    })
    .await
}

/// Finds the skill over HTTP and loads its text.
async fn load(server: &McpServer) -> Arc<str> {
    let source = McpSkillsSource::new(server.clone());
    let skills = skills_of(&source).await;
    skills[0].content().await.unwrap()
}

fn uris(remote: &HttpServer) -> Vec<String> {
    let calls = remote.calls("resources/read").into_iter();
    calls
        .map(|call| call.body["params"]["uri"].as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test]
async fn test_high_level_client_reads_resources_with_cache() {
    let remote = http_converter(0).await;
    let server = McpServer::http("skills", remote.url());
    assert_eq!(&*load(&server.build().unwrap()).await, SKILL_MD);
    assert_eq!(uris(&remote), [INDEX, SKILL]);
}

#[tokio::test]
async fn test_high_level_client_honors_positive_resource_ttl() {
    let remote = http_converter(60_000).await;
    let server = McpServer::http("skills", remote.url());
    let server = server.build().unwrap();
    for _ in 0..2 {
        assert_eq!(&*load(&server).await, SKILL_MD);
    }
    assert_eq!(uris(&remote), [INDEX, SKILL]);
}

#[tokio::test]
async fn test_high_level_client_drives_state_only_mrtr_for_skill_resource() {
    let states: Arc<Mutex<Vec<Value>>> = Arc::default();
    let seen = Arc::clone(&states);
    let fake = FakeServer::new().on("resources/read", move |params| {
        if params["uri"] == INDEX {
            return Ok(index(json!([skill_entry()])));
        }
        let state = params.get("requestState").cloned().unwrap_or_default();
        seen.lock().unwrap().push(state.clone());
        if state.is_null() {
            let result =
                json!({"resultType": "input_required", "requestState": "opaque-resource-state"});
            return Ok(result);
        }
        Ok(text(SKILL_MD))
    });
    let skill = one(&fake).await;
    assert_eq!(&*skill.content().await.unwrap(), SKILL_MD);
    let states = states.lock().unwrap().clone();
    assert_eq!(states, [Value::Null, "opaque-resource-state".into()]);
}

/// A server that has another text for each connection.
fn changing() -> FakeServer {
    let fake = FakeServer::new();
    let connects = fake.clone();
    fake.on("resources/read", move |params| {
        if params["uri"] == INDEX {
            return Ok(index(json!([skill_entry()])));
        }
        Ok(text(&format!("body {}", connects.connects())))
    })
}

#[tokio::test]
async fn test_connection_provider_follows_replacement_high_level_client() {
    let fake = changing();
    let skill = one(&fake).await;
    // The server ends the connection. The skill goes on over the next one.
    fake.drop_links();
    assert_eq!(&*skill.content().await.unwrap(), "body 2");
}

#[tokio::test]
async fn test_session_provider_resolves_live_session() {
    let fake = changing();
    let server = fake.server();
    let source = McpSkillsSource::new(server.clone());
    let skills = skills_of(&source).await;
    server.close().await;
    assert_eq!(&*skills[0].content().await.unwrap(), "body 2");
}

#[tokio::test]
async fn test_index_preserves_mcp_resource_schemes() {
    for uri in [
        "https://example.com/skills/SKILL.md",
        "file:///skills/SKILL.md",
        "custom:skills/SKILL.md",
    ] {
        let mut entry = skill_entry();
        entry["url"] = uri.into();
        let fake = server([(INDEX, index(json!([entry]))), (uri, text(SKILL_MD))]);
        assert_eq!(&*one(&fake).await.content().await.unwrap(), SKILL_MD);
        assert_eq!(reads(&fake), [INDEX, uri]);
    }
}

#[tokio::test]
async fn test_index_based_discovery_returns_skill() {
    let skill = one(&converter()).await;
    assert_eq!(skill.frontmatter().name(), "unit-converter");
    let description = skill.frontmatter().description();
    assert_eq!(description, "Convert between common units.");
    let content = skill.content().await.unwrap();
    assert!(content.contains("Body content here."));
}

#[tokio::test]
async fn test_no_index_returns_empty() {
    assert!(skills(&server([])).await.is_empty());
}

#[tokio::test]
async fn test_does_not_read_skill_md_during_discovery() {
    let fake = server([(INDEX, index(json!([skill_entry()])))]);
    assert_eq!(names(&skills(&fake).await), ["unit-converter"]);
    assert_eq!(reads(&fake), [INDEX]);
}

#[tokio::test]
async fn test_invalid_name_is_skipped() {
    let mut entry = skill_entry();
    entry["name"] = "UnitConverter".into();
    assert!(
        skills(&server([(INDEX, index(json!([entry])))]))
            .await
            .is_empty()
    );
}

#[tokio::test]
async fn test_missing_required_fields_is_skipped() {
    let entry = json!({"name": "unit-converter", "type": "skill-md"});
    assert!(
        skills(&server([(INDEX, index(json!([entry])))]))
            .await
            .is_empty()
    );
}

#[tokio::test]
async fn test_archive_missing_resource_is_skipped() {
    for missing in BOTH_MISSING {
        let fake = server_without(missing, [(INDEX, index(json!([archive_entry()])))]);
        assert!(skills(&fake).await.is_empty());
        assert_eq!(reads(&fake), [INDEX, ARCHIVE]);
    }
}

#[tokio::test]
async fn test_template_type_is_skipped() {
    let entry = json!({
        "type": "mcp-resource-template",
        "description": "Per-product documentation skill",
        "url": "skill://docs/{product}/SKILL.md",
    });
    let fake = server([(INDEX, index(json!([entry])))]);
    assert!(skills(&fake).await.is_empty());
    assert_eq!(reads(&fake), [INDEX]);
}

#[tokio::test]
async fn test_empty_index_returns_empty() {
    let fake = server([(INDEX, text(r#"{"skills": []}"#))]);
    assert!(skills(&fake).await.is_empty());
}

#[tokio::test]
async fn test_malformed_index_json_returns_empty() {
    let fake = server([(INDEX, text("not valid json"))]);
    assert!(skills(&fake).await.is_empty());
}

#[tokio::test]
async fn test_sibling_text_resource() {
    let list = "- check thing 1\n- check thing 2";
    let fake = server([
        (INDEX, index(json!([skill_entry()]))),
        ("skill://unit-converter/references/checklist.md", text(list)),
    ]);
    let found = read_text(&*one(&fake).await, "references/checklist.md").await;
    assert_eq!(found.as_deref(), Some(list));
}

#[tokio::test]
async fn test_sibling_binary_resource() {
    let icon = blob(&[1, 2, 3, 4], "application/octet-stream");
    let fake = server([
        (INDEX, index(json!([skill_entry()]))),
        ("skill://unit-converter/assets/icon.bin", icon),
    ]);
    let found = read(&*one(&fake).await, "assets/icon.bin").await;
    let expected = Content::data([1, 2, 3, 4], "application/octet-stream");
    assert_eq!(found, Some(vec![expected]));
}

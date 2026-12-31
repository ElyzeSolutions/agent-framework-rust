//! Skills of a toolbox.

use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::{ContextProvider as _, Turn};
use agent_framework_foundry::toolbox::ToolboxSkills;
use agent_framework_skills::{Skill, SkillsProvider, SkillsSource, SkillsSourceContext};
use agent_framework_testkit::Logs;
use serde_json::json;

use crate::support::{caller, echo};
use crate::toolboxes::{Remote, of};

fn context(user: &str, call: &str) -> SkillsSourceContext {
    SkillsSourceContext {
        values: of(user, call),
        ..SkillsSourceContext::default()
    }
}

async fn find(source: &dyn SkillsSource, user: &str, call: &str) -> Vec<Arc<dyn Skill>> {
    source.skills(&context(user, call)).await.unwrap()
}

/// How often the list of skills was read.
fn reads(remote: &Remote) -> usize {
    let requests = remote.http.calls("resources/read").into_iter();
    let is_index = |uri: &serde_json::Value| uri == "skill://index.json";
    requests
        .filter(|request| is_index(&request.body["params"]["uri"]))
        .count()
}

#[tokio::test]
async fn test_as_skills_provider_returns_provider() {
    let remote = Remote::start().await;
    let provider = remote.toolbox().skills().into_provider();
    let provider = provider.with_id("toolbox-skills");
    assert_eq!(provider.id(), "toolbox-skills");
    assert_eq!(remote.http.seen().len(), 0);
}

/// The names of the tools of the provider, and which need an approval.
async fn tools(provider: &SkillsProvider) -> Vec<(String, bool)> {
    let mut turn = Turn::default();
    turn.values = of("ann", "1");
    provider.before_run(&mut turn).await.unwrap();
    let tools = turn.tools.iter();
    tools
        .map(|tool| (tool.name().to_owned(), tool.spec().needs_approval))
        .collect()
}

#[tokio::test]
async fn test_as_skills_provider_requires_approval_by_default() {
    let remote = Remote::start().await;
    echo(&remote);
    let tools = tools(&remote.toolbox().skills().into_provider()).await;
    assert_ne!(tools.len(), 0);
    assert!(tools.iter().all(|(_, needs)| *needs), "{tools:?}");
}

#[tokio::test]
async fn test_as_skills_provider_forwards_approval_overrides() {
    let remote = Remote::start().await;
    echo(&remote);
    let provider = remote.toolbox().skills().into_provider();
    let provider = provider.load_without_approval().read_without_approval();
    let tools = tools(&provider.run_without_approval()).await;
    assert_ne!(tools.len(), 0);
    assert!(tools.iter().all(|(_, needs)| !needs), "{tools:?}");
}

#[tokio::test]
async fn test_skills_source_uses_connected_session() {
    let remote = Remote::start().await;
    echo(&remote);
    let toolbox = remote.toolbox();
    let skills = find(&toolbox.skills(), "ann", "1").await;
    let names: Vec<_> = skills.iter().map(|it| it.frontmatter().name()).collect();
    assert_eq!(names, ["loopback-skill"]);
    assert_eq!(remote.http.calls("initialize").len(), 1);
    // A skill of the program uses the connection of now, also after the old one ended.
    toolbox.close().await;
    skills[0].content().await.unwrap();
    assert_eq!(remote.http.calls("initialize").len(), 2);
}

#[tokio::test]
async fn test_skills_source_forwards_archive_options() {
    let logs = Logs::start();
    let remote = Remote::start().await;
    remote.answer("resources/read", |request| {
        let uri = &request.body["params"]["uri"];
        let content = if uri == "skill://index.json" {
            let skill = json!({
                "name": "packed",
                "description": "An archive.",
                "type": "archive",
                "url": "skill://packed.zip",
            });
            json!({"uri": uri, "text": json!({"skills": [skill]}).to_string()})
        } else {
            json!({"uri": uri, "blob": "UEsDBAAA", "mimeType": "application/zip"})
        };
        request.result(json!({"contents": [content]}))
    });
    let toolbox = remote.toolbox();
    let small = toolbox.skills();
    let small = small.archives(|source| Ok(source.max_archive_bytes(5)));
    assert_eq!(find(&small.unwrap(), "ann", "1").await.len(), 0);
    let warnings = logs.warnings().join("\n");
    assert!(
        warnings.contains("maximum allowed size (5 bytes)"),
        "{warnings}"
    );
    let wrong = toolbox.skills().archives(|source| source.archive_depth(0));
    assert!(wrong.is_err());
}

/// Reads the skills three times for the same call.
async fn thrice(change: impl FnOnce(ToolboxSkills) -> ToolboxSkills) -> usize {
    let remote = Remote::start().await;
    echo(&remote);
    let provider = change(remote.toolbox().skills()).into_provider();
    for _ in 0..3 {
        assert_eq!(find(&*provider.source(), "ann", "1").await.len(), 1);
    }
    reads(&remote)
}

#[tokio::test]
async fn test_as_skills_provider_caches_by_default() {
    assert_eq!(thrice(|skills| skills).await, 1);
}

#[tokio::test]
async fn test_as_skills_provider_disable_caching_rereads_every_run() {
    assert_eq!(thrice(ToolboxSkills::without_cache).await, 3);
}

#[tokio::test]
async fn test_as_skills_provider_cache_refresh_interval_rereads_after_staleness() {
    let refresh = |skills: ToolboxSkills| skills.refresh_interval(Duration::ZERO);
    assert_eq!(thrice(refresh).await, 3);
}

#[tokio::test]
async fn test_as_skills_provider_rebuilds_cache_when_platform_identity_changes() {
    let remote = Remote::start().await;
    echo(&remote);
    let source = remote.toolbox().skills().into_provider().source();
    for id in ["CALL-A", "CALL-A", "CALL-B"] {
        find(&*source, "ann", id).await;
    }
    assert_eq!(reads(&remote), 2);
}

#[tokio::test]
async fn test_skill_cache_and_materialized_content_are_principal_scoped() {
    let remote = Remote::start().await;
    echo(&remote);
    let source = remote.toolbox().skills().into_provider().source();
    let of_ann = find(&*source, "ann", "shared").await;
    let text = of_ann[0].content().await.unwrap();
    assert!(text.contains("shared"));
    let of_ben = find(&*source, "ben", "shared").await;
    assert_eq!(reads(&remote), 2);
    // The new skill does not know what the first one read already.
    of_ben[0].content().await.unwrap();
    let documents = remote.http.calls("resources/read").len() - reads(&remote);
    assert_eq!(documents, 2);
    let sessions: std::collections::BTreeSet<_> = remote
        .http
        .calls("resources/read")
        .iter()
        .map(|request| {
            (
                caller(request).to_owned(),
                request.header("mcp-session-id").is_some(),
            )
        })
        .collect();
    assert_eq!(sessions.len(), 1);
}

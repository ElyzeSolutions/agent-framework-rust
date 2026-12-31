use agent_framework_core::Settings;
use agent_framework_core::telemetry::{feature_token, features};
use agent_framework_hosting::web::{WebLimits, agent_path};
use agent_framework_hosting::{AgentState, Agents};
use agent_framework_hosting_openai::responses::ResponsesServer;
use agent_framework_testkit::ScriptedAgent;
use axum::Router;
use serde_json::json;

use crate::server::text;
use crate::site::{Site, rule};

fn named(name: &str) -> ResponsesServer {
    let agent = ScriptedAgent::saying(format!("I am {name}"));
    ResponsesServer::new(AgentState::new(
        agent.with_info(|info| info.name = Some(name.into())),
    ))
}

fn add(router: Router, path: &str, server: &ResponsesServer) -> Router {
    router.nest(path, server.router(rule(), WebLimits::default()))
}

/// `Site` puts `/v1` in front of its paths, so the routes of a test are below it.
async fn answer(router: Router, path: &str) -> String {
    let site = Site {
        router: Router::new().nest("/v1", router),
        person: "ana",
    };
    text(
        &site
            .post(&format!("{path}/responses"), &json!({"input": "Hi"}))
            .await
            .json(),
    )
}

#[tokio::test]
async fn map_open_ai_responses_marks_feature_used() {
    answer(add(Router::new(), "/one", &named("one")), "/one").await;
    let token = feature_token(&Settings::default()).unwrap();
    let (_, mask) = token.rsplit_once('.').unwrap();
    let mask = u128::from_str_radix(mask.trim_end_matches(')'), 16).unwrap();
    for feature in [features::HOSTING, features::HOSTING_RESPONSES] {
        assert_ne!(mask >> feature & 1, 0, "{token}");
    }
}

fn check_names(names: &[&str], is_valid: bool) {
    for name in names {
        match agent_path(name) {
            Ok(path) => assert!(is_valid && path == format!("/{name}/v1"), "{path}"),
            Err(error) => {
                assert!(!is_valid, "{name}");
                assert!(error.message().contains("invalid for URL routes"));
            }
        }
    }
}

#[test]
fn map_open_ai_responses_invalid_agent_name_characters_throws_argument_exception() {
    let names = [
        "agent with spaces",
        "agent<script>",
        "agent\nwith\nnewlines",
        "agent\twith\ttabs",
        "agent?query",
        "agent#fragment",
        "",
        "..",
        "a/b",
        "{a}",
    ];
    check_names(&names, false);
}

#[test]
fn map_open_ai_responses_valid_agent_name_characters_does_not_throw() {
    let names = [
        "agent-name",
        "agent_name",
        "agent.name",
        "agent123",
        "123agent",
        "AGENT",
        "my-agent_v1.0",
    ];
    check_names(&names, true);
}

#[tokio::test]
async fn map_open_ai_responses_with_custom_path_accepts_valid_path() {
    let router = add(Router::new(), "/custom/path", &named("one"));
    assert_eq!(answer(router, "/custom/path").await, "I am one");
}

#[tokio::test]
async fn map_open_ai_responses_multiple_agents_succeeds() {
    let mut router = Router::new();
    for name in ["agent1", "agent2"] {
        router = add(router, &agent_path(name).unwrap(), &named(name));
    }
    assert_eq!(answer(router.clone(), "/agent1/v1").await, "I am agent1");
    assert_eq!(answer(router, "/agent2/v1").await, "I am agent2");
}

#[tokio::test]
async fn map_open_ai_responses_long_agent_name_succeeds() {
    let name = "a".repeat(100);
    let path = agent_path(&name).unwrap();
    let router = add(Router::new(), &path, &named(&name));
    assert_eq!(answer(router, &path).await, format!("I am {name}"));
}

#[tokio::test]
async fn map_open_ai_responses_without_agent_succeeds() {
    let agent = AgentState::new(
        ScriptedAgent::saying("Ok").with_info(|info| info.name = Some("one".into())),
    );
    let server = ResponsesServer::choosing(Agents::new().with(agent).unwrap());
    let router = Router::new().nest("/any", server.router(rule(), WebLimits::default()));
    let site = Site {
        router: Router::new().nest("/v1", router),
        person: "ana",
    };
    let body = json!({"input": "Hi", "agent": {"name": "one"}});
    assert_eq!(text(&site.post("/any/responses", &body).await.json()), "Ok");
}

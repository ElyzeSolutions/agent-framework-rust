//! What a host reads from a request, and what a log can show.

use std::sync::Arc;

use agent_framework_agent::ChatAgent;
use agent_framework_core::Environment;
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_foundry_hosting::{
    AgentSource, ExtraFields, HostConfig, InvalidHostedRequest, RequestContext, RequestScope,
};
use agent_framework_testkit::{FakeClient, Logs, Reply};
use http::HeaderMap;

fn headers(all: &[(&'static str, &str)]) -> HeaderMap {
    let mut map = HeaderMap::new();
    for (name, value) in all {
        map.append(*name, value.parse().unwrap());
    }
    map
}

#[test]
fn the_user_comes_from_one_header() {
    let map = headers(&[
        ("x-agent-user-id", "user-1"),
        ("x-agent-foundry-call-id", "call-1"),
        ("x-client-app", "web"),
        ("authorization", "Bearer secret"),
    ]);
    let context = RequestContext::from_headers(&map, "id").unwrap();
    assert_eq!(context.user_id.as_deref(), Some("user-1"));
    assert_eq!(context.call_id.as_ref().unwrap().as_str(), "call-1");
    assert_eq!(context.client_headers.len(), 1);
    let shown = format!("{context:?}");
    assert!(!shown.contains("user-1") && !shown.contains("call-1") && !shown.contains("web"));

    let twice = headers(&[("x-agent-user-id", "a"), ("x-agent-user-id", "b")]);
    assert!(RequestContext::from_headers(&twice, "id").is_err());
    let blank = headers(&[("x-agent-user-id", "  ")]);
    let context = RequestContext::from_headers(&blank, "id").unwrap();
    assert_eq!(context.user_id, None);
}

fn read(all: &[(&'static str, &str)]) -> Result<HostConfig> {
    let start = Environment::empty();
    let environment = all
        .iter()
        .fold(start, |env, (name, value)| env.with(*name, *value));
    HostConfig::read(&environment)
}

#[test]
fn settings_come_from_variables() {
    let config = read(&[
        ("FOUNDRY_HOSTING_ENVIRONMENT", "prod"),
        ("FOUNDRY_AGENT_NAME", "helper"),
        ("FOUNDRY_AGENT_VERSION", "3"),
        ("FOUNDRY_AGENT_SESSION_ID", "sandbox"),
        ("PORT", "9000"),
        ("SSE_KEEPALIVE_INTERVAL", "0"),
        ("HOME", "/home/me"),
    ])
    .unwrap();
    assert!(config.is_hosted);
    assert_eq!(config.agent_id(), "helper:3");
    assert_eq!((config.port, config.silence), (9000, None));
    assert_eq!(config.state_root.to_str(), Some("/home/me/.agentserver"));
    assert_eq!(read(&[]).unwrap().port, 8088);
    for (name, value) in [
        ("PORT", "0"),
        ("PORT", "x"),
        ("SSE_KEEPALIVE_INTERVAL", "1.5"),
    ] {
        assert!(
            read(&[(name, value)])
                .unwrap_err()
                .to_string()
                .contains(name)
        );
    }
    let guid = [
        ("FOUNDRY_HOSTING_ENVIRONMENT", "1"),
        ("FOUNDRY_AGENT_SESSION_GUID", "XYZ"),
    ];
    assert!(read(&guid).is_err());
}

#[test]
fn unknown_fields_follow_the_rule() {
    let logs = Logs::start();
    let names = ["b", "a\nforged line", "b"];
    ExtraFields::Ignore.check(names, "responses").unwrap();
    assert_eq!(logs.lines(), []);
    ExtraFields::Warn.check(names, "responses").unwrap();
    let lines = logs.lines();
    assert_eq!(lines.len(), 1);
    assert!(!lines[0].1.contains('\n'));
    let error = ExtraFields::Refuse.check(["b", "a"], "responses");
    let text = error.unwrap_err().message().to_owned();
    assert!(text.contains("parser: a, b. Supply parse_input"));
    ExtraFields::Refuse.check([], "responses").unwrap();
}

/// The caller must not read a text that the program wrapped into another error.
#[test]
fn only_a_direct_refusal_is_for_the_caller() {
    let refusal: Error = InvalidHostedRequest::new("Send a word.").into();
    assert!(InvalidHostedRequest::find(&refusal).is_some());
    let other = Error::new(ErrorKind::Agent, "private").with_source(refusal);
    assert!(InvalidHostedRequest::find(&other).is_none());
}

#[tokio::test]
async fn a_factory_sees_the_request() {
    let source = AgentSource::from_factory(|request: Arc<String>| async move {
        if request.is_empty() {
            return Err(InvalidHostedRequest::new("no name").into());
        }
        let client = FakeClient::new([] as [Reply; 0]);
        ChatAgent::builder(client).name(request.as_str()).build()
    });
    let agent = source.agent(&Arc::new("ana".to_owned())).await.unwrap();
    assert_eq!(agent.info().name.as_deref(), Some("ana"));
    let error = source.agent(&Arc::default()).await.err().unwrap();
    assert!(InvalidHostedRequest::find(&error).is_some());
}

/// The address counts only when the settings name no session.
#[test]
fn a_route_can_name_the_session() {
    let map = headers(&[
        ("x-agent-user-id", "user-1"),
        ("x-agent-foundry-call-id", "call-1"),
    ]);
    let mut context = RequestContext::from_headers(&map, "id").unwrap();
    let config = |session: &str| HostConfig {
        is_hosted: true,
        session_id: session.to_owned(),
        ..HostConfig::default()
    };
    context.session_id = Some("route".into());
    let scope = RequestScope::of_route(&config(""), &context, "route").unwrap();
    assert_eq!(
        (scope.session_id(), scope.user_id()),
        ("route", Some("user-1"))
    );
    assert!(RequestScope::of_route(&config("other"), &context, "route").is_err());
    assert!(RequestScope::of_route(&config(""), &context, "").is_err());
    context.call_id = None;
    assert!(RequestScope::of_route(&config(""), &context, "route").is_err());
}

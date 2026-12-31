//! A person must give a consent before the agent can work.

use std::sync::Arc;

use agent_framework_core::types::{Content, Error, ErrorKind};
use agent_framework_foundry::toolbox::ConsentOrigins;
use agent_framework_foundry_hosting::AgentSource;
use agent_framework_foundry_hosting_responses::testkit::Tracker;
use agent_framework_foundry_hosting_responses::{HistorySource, ResponsesHost, ResponsesRequest};
use agent_framework_testkit::{ActingAgent, Logs};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::support::models::kept;
use crate::support::sessions::Sessions;
use crate::support::{
    CONSENT_LINK, Caller, Reply, agent, consent, content, host, host_of, says, stream, telemetry,
    text,
};

fn asking(link: &str) -> Content {
    let label = json!({"server_label": "Foundry Toolbox"});
    content(json!({
        "type": "oauth_consent_request", "consent_link": link,
        "additional_properties": {"server_label": "Foundry Toolbox", "openai": label},
    }))
}

fn needs(link: &str) -> Error {
    Error::new(ErrorKind::UserInputRequired, "consent required").with_detail(vec![asking(link)])
}

/// Makes this agent, but not in the calls with these numbers. Those fail with the error.
fn failing(
    agent: &ActingAgent,
    calls: &'static [usize],
    error: Error,
) -> AgentSource<ResponsesRequest> {
    let (agent, count) = (agent.clone(), AtomicUsize::new(0));
    AgentSource::from_factory(move |_: Arc<ResponsesRequest>| {
        let number = count.fetch_add(1, Ordering::SeqCst);
        let is_broken = calls.contains(&number);
        std::future::ready(if is_broken {
            Err(error.clone())
        } else {
            Ok(agent.clone())
        })
    })
}

/// A host whose toolbox needs a consent at this place when the agent is made.
fn needing(link: &str) -> (ActingAgent, ResponsesHost) {
    let agent = says("hi");
    let host = host_of(failing(&agent, &[0], needs(link)));
    (agent, host)
}

/// The turn waits for the person, and it has no reason.
fn assert_waits(reply: &Reply, link: &str) {
    let answer = reply.answer();
    assert_eq!(answer["status"], "incomplete", "{answer}");
    assert_eq!(answer["incomplete_details"], Value::Null);
    let output = answer["output"].as_array().unwrap();
    assert_eq!(output.len(), 1);
    assert_eq!(output[0]["type"], "oauth_consent_request");
    assert_eq!(output[0]["consent_link"], link);
    assert_eq!(output[0]["server_label"], "Foundry Toolbox");
}

/// The turn failed, and the caller does not see the page.
fn assert_hidden(reply: &Reply, link: &str) {
    let answer = reply.answer();
    assert_eq!(answer["status"], "failed", "{answer}");
    assert_eq!(answer["output"], json!([]));
    assert!(!reply.body.contains(link));
}

#[tokio::test]
async fn test_default_origin_allowlist_rejects_an_unknown_consent_origin() {
    for is_stream in [false, true] {
        let link = "https://external.example/authorize";
        let (agent, host) = needing(link);
        assert_hidden(&Caller::local(host).say("hello", is_stream).await, link);
        assert!(agent.requests().is_empty());
    }
}

/// Python writes the place of the page into the log, and the page with a switch. Here the log never has it, also not with the switch.
#[tokio::test]
async fn test_connect_time_consent_link_is_logged_by_origin_unless_sensitive_data_is_enabled() {
    let link = "https://logic-apis-eastus.consent.azure-apihub.net/login?data=per-user-state";
    for is_sensitive in [false, true] {
        let logs = Logs::start();
        let host = needing(link).1.telemetry(telemetry(is_sensitive));
        let reply = Caller::local(host).say("hello", false).await;
        assert_waits(&reply, link);
        let lines = logs.texts().join("\n");
        assert!(lines.contains("needs the consent of a person"), "{lines}");
        assert!(!lines.contains("per-user-state"));
    }
}

fn only_example(host: ResponsesHost) -> ResponsesHost {
    host.consent_origins(ConsentOrigins::only(["https://auth.example.com"]).unwrap())
}

#[tokio::test]
async fn test_configured_origin_allowlist_accepts_connect_time_consent() {
    let link = "https://auth.example.com/authorize?state=1";
    let host = only_example(needing(link).1);
    assert_waits(&Caller::local(host).say("hello", false).await, link);
}

#[tokio::test]
async fn test_configured_origin_allowlist_rejects_connect_time_consent() {
    let logs = Logs::start();
    let link = "https://other.example.com/authorize";
    let (agent, host) = needing(link);
    let reply = Caller::local(only_example(host)).say("hello", false).await;
    assert_hidden(&reply, link);
    let text = "must include an allowed safe HTTPS consent link";
    reply.assert_failed(text);
    let lines = logs.texts().join("\n");
    assert!(lines.contains("Hosted Responses failure") && lines.contains("error_type"));
    assert!(!lines.contains("other.example.com"));
    assert!(agent.requests().is_empty());
}

#[tokio::test]
async fn test_connect_time_consent_rejects_unsafe_links() {
    let link = "javascript:alert(1)";
    let (agent, host) = needing(link);
    assert_hidden(&Caller::local(host).say("hello", false).await, link);
    assert!(agent.requests().is_empty());
}

#[tokio::test]
async fn test_non_streaming_consent_error_emits_oauth_output_item() {
    let (agent, host) = needing(CONSENT_LINK);
    let reply = Caller::local(host).say("hello", false).await;
    assert_waits(&reply, CONSENT_LINK);
    assert!(agent.requests().is_empty());
}

#[tokio::test]
async fn test_streaming_consent_error_emits_oauth_output_item() {
    let (agent, host) = needing(CONSENT_LINK);
    let reply = Caller::local(host).say("hello", true).await;
    assert_waits(&reply, CONSENT_LINK);
    let events = reply.events();
    let types = crate::support::types(&events);
    let expected = [
        "response.created",
        "response.in_progress",
        "response.output_item.added",
        "response.output_item.done",
        "response.incomplete",
    ];
    assert_eq!(types, expected);
    assert!(agent.requests().is_empty());
}

#[tokio::test]
async fn test_non_consent_error_during_entry_propagates() {
    let agent = says("hi");
    let error = Error::new(ErrorKind::Other, "boom");
    let caller = Caller::local(host_of(failing(&agent, &[0], error)));
    let reply = caller.say("hello", false).await;
    reply.assert_broken();
    assert_eq!(reply.answer()["output"], json!([]));
    assert!(agent.requests().is_empty());
}

#[tokio::test]
async fn test_retry_after_consent_succeeds() {
    let agent = says("hello!");
    let caller = Caller::local(host_of(failing(&agent, &[0], consent())));
    let first = caller.say("first", false).await;
    assert_waits(&first, CONSENT_LINK);
    assert!(agent.requests().is_empty());
    let second = caller.follow("second", false, &first).await;
    assert_eq!(second.text(), "hello!");
    assert_eq!(agent.requests().len(), 1);
}

#[tokio::test]
async fn test_connect_time_consent_preserves_an_existing_session() {
    let agent = says("hello!");
    let sessions = Sessions::default();
    let host = host_of(failing(&agent, &[1], consent())).sessions(Arc::new(sessions.clone()));
    let caller = Caller::local(host);
    let first = caller.say("first", false).await;
    let session = sessions.get(&first.id()).unwrap();
    session.set("marker", "preserved".to_owned());
    sessions.put(&first.id(), &session);
    let waits = caller.follow("second", false, &first).await;
    assert_waits(&waits, CONSENT_LINK);
    assert_eq!(
        sessions.state(&waits.id(), "marker"),
        Some(json!("preserved"))
    );
}

#[test]
fn test_recovered_consent_is_tracked_and_not_emitted_twice() {
    let mut tracker = Tracker::new("response-1");
    tracker.add(&asking(CONSENT_LINK), None, None).unwrap();
    let mut restored = tracker.restart().unwrap();
    assert!(restored.asks_consent());
    restored.add(&asking(CONSENT_LINK), None, None).unwrap();
    assert!(restored.events().is_empty());
    assert_eq!(restored.items().len(), 1);
}

#[tokio::test]
async fn test_mid_run_consent_is_persisted_without_an_incomplete_reason() {
    let agent = agent(stream(vec![vec![asking(CONSENT_LINK)]]));
    let caller = Caller::local(host(&agent));
    let reply = caller.say("hello", false).await;
    assert_waits(&reply, CONSENT_LINK);
    let stored = caller.get(&format!("/responses/{}", reply.id())).await;
    assert_waits(&stored, CONSENT_LINK);
}

#[tokio::test]
async fn test_streaming_mid_run_consent_is_emitted_once_and_can_be_retried() {
    let twice = vec![vec![asking(CONSENT_LINK)], vec![asking(CONSENT_LINK)]];
    let agent = agent(stream(twice)).then(stream(vec![vec![text("tool result")]]));
    let caller = Caller::local(host(&agent));
    let first = caller.say("first", true).await;
    assert_waits(&first, CONSENT_LINK);
    assert_eq!(first.events_of("response.output_item.added").len(), 1);
    caller.follow("second", false, &first).await.complete();
    assert_eq!(agent.requests().len(), 2);
}

#[tokio::test]
async fn test_mid_run_consent_rejects_unsafe_links() {
    let links = [
        "http://consent.example.com/obo",
        "javascript:alert(1)",
        "https://user@consent.example.com/obo",
        "https://test.consent.azure-apihub.net:invalid/obo",
        "https://cons ent.example.com/obo",
        "https://%zz.example.com/obo",
        "https://%0d%0a.example.com/obo",
        "https://[::::]/obo",
        "https://[example.com]/obo",
        "https://[::1]evil.com/obo",
        "https://external.example/authorize",
    ];
    for link in links {
        let agent = agent(stream(vec![vec![asking(link)]]));
        assert_hidden(&Caller::local(host(&agent)).say("hello", false).await, link);
    }
}

#[tokio::test]
async fn test_mid_run_consent_rejects_origin_outside_configured_allowlist() {
    let link = "https://other.example.com/authorize";
    let (host, _) = kept(agent(stream(vec![vec![asking(link)]])), HistorySource::Host);
    let reply = Caller::local(only_example(host)).say("hello", false).await;
    assert_hidden(&reply, link);
}

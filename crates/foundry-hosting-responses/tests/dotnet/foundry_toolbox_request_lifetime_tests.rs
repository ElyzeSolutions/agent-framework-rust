//! `FoundryToolboxRequestLifetimeTests.cs`: each answer opens the toolboxes for its own caller, and ends the connections.

use std::collections::BTreeSet;
use std::sync::Arc;

use agent_framework_agent::ChatAgent;
use agent_framework_testkit::{FakeClient, answer, in_time, results, say};
use serde_json::json;

use crate::boxes::{Eager, calling, host_with};
use crate::support::approvals::{By, decide};
use crate::support::crash::Life;
use crate::support::sessions::{Sessions, until};
use crate::support::{Caller, call, local};
use crate::toolboxes::{CALL_ID, LINK, NEEDS_CONSENT, Remote, consent, ruled};

const SESSION: &str = "mcp-session-id";

/// The sessions of the requests with this method.
fn sessions(remote: &Remote, method: &str) -> Vec<String> {
    let headers = remote.headers(method, SESSION).into_iter();
    headers.map(Option::unwrap).collect()
}

/// The sessions that the client ended.
fn ended(remote: &Remote) -> BTreeSet<String> {
    let seen = remote.http.seen().into_iter();
    seen.filter(|request| request.method == "DELETE")
        .map(|request| request.header(SESSION).unwrap().to_owned())
        .collect()
}

/// The call that opened this session. The first message in each session is the one that ends its start.
fn opener(remote: &Remote, session: &str) -> Option<String> {
    let starts = remote.http.calls("notifications/initialized");
    let start = starts
        .iter()
        .find(|request| request.header(SESSION) == Some(session));
    start.unwrap().header(CALL_ID).map(str::to_owned)
}

fn all(calls: &[&str]) -> Vec<Option<String>> {
    calls.iter().map(|call| Some((*call).to_owned())).collect()
}

#[tokio::test]
async fn start_async_opens_no_toolbox_connection_async() {
    let remote = Remote::start().await;
    let caller = Caller::local(host_with(Eager::new(), [remote.toolbox()]));
    let ready = caller.ask("GET", "/readiness", "").await;
    assert_eq!(ready.status(), 200);
    assert!(remote.http.seen().is_empty());
}

#[tokio::test]
async fn create_async_tool_call_runs_on_session_opened_for_its_call_id_async() {
    let remote = Remote::start().await;
    let caller = Caller::local(host_with(Eager::new(), [remote.toolbox()]));
    for call_id in ["call-a", "call-b"] {
        calling(&caller, call_id)
            .say("What is the weather?", false)
            .await
            .complete();
    }
    assert_eq!(
        remote.headers("tools/call", CALL_ID),
        all(&["call-a", "call-b"])
    );
    let used = sessions(&remote, "tools/call");
    assert_ne!(used[0], used[1]);
    let openers: Vec<_> = used
        .iter()
        .map(|session| opener(&remote, session))
        .collect();
    assert_eq!(openers, all(&["call-a", "call-b"]));
}

#[tokio::test]
async fn create_async_discovers_tools_for_the_caller_async() {
    let remote = Remote::start().await;
    remote.answer("tools/list", |request| {
        let call = request.header(CALL_ID).unwrap_or("nobody");
        let name = format!("tool_for_{}", call.replace('-', "_"));
        request.result(json!({"tools": [ruled(&name, "never".into())]}))
    });
    let agent = Eager::looking();
    let caller = Caller::local(host_with(agent.clone(), [remote.toolbox()]));
    calling(&caller, "call-a")
        .say("What is the weather?", false)
        .await
        .complete();
    assert_eq!(agent.seen(), [["tool_for_call_a"]]);
}

#[tokio::test]
async fn create_async_caller_needs_consent_at_discovery_surfaces_consent_request_async() {
    let remote = Remote::start().await;
    remote.fail("tools/list", NEEDS_CONSENT, consent());
    let agent = Eager::new();
    let caller = Caller::local(host_with(agent.clone(), [remote.toolbox()]));
    let caller = calling(&caller, "call-consent");
    for is_stream in [false, true] {
        let answer = caller.say("Send a mail", is_stream).await.answer();
        assert_eq!(answer["status"], "incomplete", "{answer}");
        let output = answer["output"].as_array().unwrap();
        assert_eq!(output.len(), 1);
        assert_eq!(output[0]["type"], "oauth_consent_request");
        assert_eq!(output[0]["consent_link"], LINK);
    }
    assert!(agent.seen().is_empty());

    // The person gave the consent, and the next request works.
    remote.repair();
    caller.say("Send a mail", false).await.complete();
    assert_eq!(agent.seen(), [["get_weather"]]);
}

#[tokio::test]
async fn create_async_ends_every_mcp_session_when_the_response_completes_async() {
    let remote = Remote::start().await;
    let caller = Caller::local(host_with(Eager::new(), [remote.toolbox()]));
    calling(&caller, "call-a")
        .say("What is the weather?", true)
        .await
        .complete();
    assert_eq!(remote.ends(), 1);
    let used: BTreeSet<_> = sessions(&remote, "tools/call").into_iter().collect();
    assert_eq!(ended(&remote), used);
}

#[tokio::test]
async fn create_async_concurrent_responses_with_the_same_call_id_use_independent_sessions_async() {
    let remote = Remote::start().await;
    let caller = Caller::local(host_with(Eager::meeting(2), [remote.toolbox()]));
    let caller = calling(&caller, "call-dup");
    let (one, other) = tokio::join!(caller.say("One", false), caller.say("Other", false));
    one.complete();
    other.complete();
    let used = sessions(&remote, "tools/call");
    let different: BTreeSet<_> = used.iter().cloned().collect();
    assert_eq!((used.len(), different.len()), (2, 2));
    assert_eq!(ended(&remote), different);
}

#[tokio::test]
async fn create_async_opens_configured_toolboxes_concurrently_async() {
    let remote = Remote::start().await;
    remote.answer("tools/list", |request| {
        let name = request.path.split('/').nth(2).unwrap();
        request.result(json!({"tools": [ruled(&format!("{name}_tool"), "never".into())]}))
    });
    let gate = remote.hold("initialize");
    let calendar = remote.builder().endpoint(remote.endpoint("calendar"));
    let agent = Eager::looking();
    let toolboxes = [remote.toolbox(), calendar.build().unwrap()];
    let caller = calling(
        &Caller::local(host_with(agent.clone(), toolboxes)),
        "call-a",
    );
    let both = async {
        gate.arrival().await;
        gate.arrival().await;
        gate.open();
    };
    let (reply, ()) = tokio::join!(caller.say("What is the weather?", false), both);
    reply.complete();
    assert_eq!(agent.seen(), [["weather_tool", "calendar_tool"]]);
}

async fn approval_in_a_later_answer(approves: bool) {
    let remote = Remote::start().await;
    remote.set_tools([ruled("get_weather", "always".into())]);
    let client = FakeClient::new([
        answer(vec![call(
            "call_weather",
            "get_weather",
            json!({"city": "Amsterdam"}),
        )]),
        say("Done."),
    ]);
    let agent = ChatAgent::builder(client.clone()).build().unwrap();
    let caller = Caller::local(host_with(agent, [remote.toolbox()]));
    let first = calling(&caller, "call-a")
        .say("What is the weather?", false)
        .await;
    first.complete();
    assert_eq!(remote.ends(), 1);
    assert!(remote.http.calls("tools/call").is_empty());
    let first_sessions = ended(&remote);

    let decision = vec![decide(&first.question(), approves)];
    let second = calling(&caller, "call-b");
    let second = second.items(decision, false, By::Answer.next(&first)).await;
    second.complete();
    assert_eq!(client.calls(), 2);
    let request = client.requests().pop().unwrap();
    let messages: Vec<_> = request.messages.visible().cloned().collect();
    let results = results(&messages);
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].0, "call_weather");
    assert_eq!(results[0].1 == "Sunny", approves, "{results:?}");
    let calls = remote.http.calls("tools/call");
    assert_eq!(calls.len(), usize::from(approves));
    if approves {
        assert_eq!(calls[0].header(CALL_ID), Some("call-b"));
        assert_eq!(
            calls[0].body["params"]["arguments"],
            json!({"city": "Amsterdam"})
        );
        let used = calls[0].header(SESSION).unwrap();
        assert!(!first_sessions.contains(used));
        assert_eq!(opener(&remote, used).as_deref(), Some("call-b"));
    }
    assert_eq!(remote.ends(), 2);
}

#[tokio::test]
async fn create_async_approval_answered_in_later_response_runs_on_that_responses_session_async() {
    for approves in [true, false] {
        approval_in_a_later_answer(approves).await;
    }
}

#[tokio::test]
async fn create_async_shutdown_while_opening_toolboxes_stops_before_the_agent_runs_async() {
    let remote = Remote::start().await;
    remote.silence("initialize");
    let agent = Eager::new();
    let sessions = Sessions::default();
    let host = host_with(agent.clone(), [remote.toolbox()]);
    let life = Life::new(host.sessions(Arc::new(sessions.clone())), local());
    let caller = calling(&life.caller, "call-a");
    let more = json!({"background": true});
    let reply = caller.say_with("What is the weather?", false, more).await;
    let id = reply.json()["id"].as_str().unwrap().to_owned();
    until(|| !remote.http.calls("initialize").is_empty()).await;
    in_time(life.end()).await;
    let answer = caller.get(&format!("/responses/{id}")).await.json();
    assert_ne!(answer["status"], "completed", "{answer}");
    assert_eq!(answer["output"], json!([]));
    assert!(agent.seen().is_empty());
    assert!(sessions.saved().is_empty());
}

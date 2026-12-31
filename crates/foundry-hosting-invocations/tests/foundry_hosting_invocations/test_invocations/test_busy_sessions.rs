//! One session has one turn at a time.

use std::sync::Arc;

use agent_framework_foundry_hosting::AgentSource;
use agent_framework_foundry_hosting_invocations::InvocationsHost;
use agent_framework_testkit::{Act, ActingAgent, in_time, text_updates};
use serde_json::json;

use super::slow::Slow;
use super::{factory, host};
use crate::support::sessions::Sessions;
use crate::support::{Caller, Reader, delta, done, events, until};

fn slow_host(agent: &Slow, sessions: &Sessions) -> InvocationsHost {
    let source = AgentSource::new(agent.clone()).unwrap();
    InvocationsHost::new(source).sessions(Arc::new(sessions.clone()))
}

#[tokio::test]
async fn test_second_request_for_a_busy_session_is_rejected_at_once() {
    for (is_stream, is_second_stream) in
        [(false, false), (false, true), (true, false), (true, true)]
    {
        let (agent, sessions) = (Slow::new("first"), Sessions::default());
        let caller = Caller::local(slow_host(&agent, &sessions));
        let first = {
            let caller = caller.clone();
            tokio::spawn(async move { caller.say("first", is_stream).await.text() })
        };
        until(|| agent.started() == 1).await;
        // It does not wait and does not run. It is JSON, also for a stream.
        let refused = caller.say("next", is_second_stream).await;
        assert_eq!(refused.status, 400);
        refused.assert_locked();
        assert_eq!(agent.started(), 1);
        agent.go_on();
        assert_eq!(in_time(first).await.unwrap(), "1");
        // The same request works now, and it sees the state of the first turn.
        assert_eq!(caller.say("next", is_stream).await.text(), "2");
        assert_eq!(sessions.state("session", "turn"), Some(json!(2)));
    }
}

#[tokio::test]
async fn test_sessions_do_not_block_each_other() {
    let agent = Slow::new("wait");
    let caller = Caller::local(slow_host(&agent, &Sessions::default()));
    let waiting = {
        let caller = caller.with_session("session-a");
        tokio::spawn(async move { caller.say("wait", false).await.text() })
    };
    until(|| agent.started() == 1).await;
    assert_eq!(
        caller
            .with_session("session-b")
            .say("go", false)
            .await
            .text(),
        "1"
    );
    agent.go_on();
    assert_eq!(in_time(waiting).await.unwrap(), "1");
}

#[tokio::test]
async fn test_session_stays_busy_until_a_disconnected_stream_saved_its_partial_state() {
    let agent = ActingAgent::new(Act::Wait(text_updates("msg-1", &["partial"])));
    let (agent, sessions) = (agent.then(Act::say("ok")), Sessions::default());
    let caller = Caller::local(host(&agent, &sessions));
    sessions.hold(true);
    let body = json!({"messages": "first", "stream": true});
    let mut reader = Reader::new(caller.open(&body).await);
    assert_eq!(events(&reader.next().await.unwrap()), [delta("partial")]);
    drop(reader);
    until(|| sessions.saved().len() == 1).await;
    // The turn still writes its state. A new one would read the state before it.
    caller.say("next", false).await.assert_locked();
    assert_eq!(agent.requests().len(), 1);
    sessions.hold(false);
    until(|| sessions.get("session").is_some()).await;
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    assert_eq!(caller.say("next", false).await.text(), "ok");
    assert_eq!(sessions.state("session", "runs"), Some(json!(2)));
}

#[tokio::test]
async fn test_stream_that_is_never_sent_frees_its_session() {
    let agent = ActingAgent::saying("ok");
    let caller = Caller::local(host(&agent, &Sessions::default()));
    let body = json!({"messages": "hello", "stream": true});
    let abandoned = caller.open(&body).await;
    caller.say("hello", false).await.assert_locked();
    drop(abandoned);
    assert_eq!(caller.say("hello", false).await.text(), "ok");
    assert_eq!(agent.requests().len(), 1);
}

#[tokio::test]
async fn test_http_route_restores_session_across_hosts_and_factory_agents() {
    let (agent, sessions) = (ActingAgent::streaming(&["ok"]), Sessions::default());
    let hosts = [(); 2].map(|()| Caller::local(factory(&agent, &sessions)).with_session("asgi-1"));
    for (turn, caller) in (1..).zip(&hosts) {
        let reply = caller.say("hello", false).await;
        assert_eq!(reply.json(), json!({"response": "ok"}));
        assert_eq!(reply.headers["x-agent-session-id"], "asgi-1");
        assert_eq!(sessions.state("asgi-1", "runs"), Some(json!(turn)));
    }
    let streamed = hosts[1].say("turn-3", true).await;
    assert_eq!(streamed.events(), [delta("ok"), done("asgi-1")]);
    assert_eq!(agent.requests().len(), 3);
    assert_eq!(sessions.state("asgi-1", "runs"), Some(json!(3)));
}

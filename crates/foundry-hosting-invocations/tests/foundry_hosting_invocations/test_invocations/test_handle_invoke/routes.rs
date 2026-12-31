//! Who asks, and which session it is.

use agent_framework_core::Delivery;
use agent_framework_foundry_hosting::CallId;
use agent_framework_testkit::ActingAgent;
use serde_json::json;

use super::super::host;
use super::session;
use crate::support::sessions::Sessions;
use crate::support::{Caller, delta, done, hosted, read};

fn agent() -> ActingAgent {
    ActingAgent::streaming(&["ok"])
}

#[tokio::test]
async fn test_sdk_routes_explicit_query_but_not_generated_session_without_env() {
    let agent = agent();
    let caller = Caller::hosted(host(&agent, &Sessions::default()));
    let routed = caller.with_session("sandbox-1").say("hello", false).await;
    assert_eq!(routed.text(), "ok");
    assert_eq!(routed.headers["x-agent-session-id"], "sandbox-1");
    assert_eq!(session(&agent, 0).id(), r#"["sandbox-1","user-1"]"#);
    let generated = caller.without_session().say("hello", false).await;
    let (status, _, text) = generated.failure();
    assert_eq!(status, 500);
    assert!(text.contains("explicit routed agent_session_id query parameter"));
    let twice = caller.with_session("sandbox-1&agent_session_id=sandbox-2");
    let (status, _, text) = twice.say("hello", false).await.failure();
    assert_eq!(status, 500);
    assert!(text.contains("exactly one agent_session_id"));
    assert_eq!(agent.requests().len(), 1);
}

#[tokio::test]
async fn test_sdk_local_request_without_session_query_keeps_single_user_fallback() {
    let agent = agent();
    let caller = Caller::local(host(&agent, &Sessions::default()));
    let reply = caller.without_session().say("hello", false).await;
    assert_eq!(reply.text(), "ok");
    assert_eq!(reply.headers["x-agent-session-id"], session(&agent, 0).id());
}

#[tokio::test]
async fn test_hosted_routed_query_works_without_configured_session() {
    for is_stream in [false, true] {
        let agent = agent();
        let caller = Caller::hosted(host(&agent, &Sessions::default()));
        let reply = caller
            .with_session("sandbox-1")
            .say("hello", is_stream)
            .await;
        assert_eq!(reply.text(), "ok");
        assert_eq!(session(&agent, 0).id(), r#"["sandbox-1","user-1"]"#);
    }
}

#[tokio::test]
async fn test_hosted_routed_stream_captures_request_context() {
    for is_stream in [false, true] {
        let sessions = Sessions::default();
        let caller = Caller::hosted(host(&agent(), &sessions)).with_session("sandbox-1");
        let body = json!({"messages": "hello", "stream": is_stream});
        let response = caller.open(&body).await;
        if is_stream {
            assert_eq!(sessions.contexts().len(), 0);
        }
        assert_eq!(read(response).await.text(), "ok");
        let contexts = sessions.contexts();
        assert_eq!(contexts.len(), 1);
        assert_eq!(contexts[0].user_id.as_deref(), Some("user-1"));
        assert_eq!(contexts[0].call_id, Some(CallId::new("call-1")));
        assert_eq!(contexts[0].session_id.as_deref(), Some("sandbox-1"));
        assert_eq!(sessions.saved().len(), 1);
    }
}

/// In Python the session of the context can differ from the one in the address. Here the address is the only source.
#[tokio::test]
async fn test_hosted_invocation_rejects_unverified_route_before_storage() {
    let route = "explicit routed agent_session_id";
    let plain = json!({"messages": "hello"});
    let named = json!({"messages": "hello", "agent_session_id": "sandbox-1"});
    let cases = [
        ("", None, &plain, true, route),
        ("", None, &named, true, route),
        ("", Some(""), &plain, true, route),
        (
            "",
            Some("sandbox-1"),
            &plain,
            false,
            "trusted user ID and call ID",
        ),
        (
            "sandbox-1",
            Some("other-sandbox"),
            &plain,
            true,
            "does not match",
        ),
    ];
    for (configured, query, body, has_call, text) in cases {
        let (agent, sessions) = (agent(), Sessions::default());
        let caller = Caller::new(host(&agent, &sessions), hosted(configured));
        let caller = caller.with_header("x-agent-user-id", "user-1");
        let caller = match query {
            Some(query) => caller.with_session(query),
            None => caller.without_session(),
        };
        let caller = if has_call {
            caller.with_header("x-agent-foundry-call-id", "call-1")
        } else {
            caller
        };
        let reply = caller.send(body).await;
        let (status, _, message) = reply.failure();
        assert_eq!(status, 500);
        assert!(message.contains(text), "{message}");
        assert_eq!(reply.headers["x-platform-error-source"], "platform");
        assert!(agent.requests().is_empty() && sessions.contexts().is_empty());
    }
}

#[tokio::test]
async fn test_hosted_invocation_matching_config_and_query_succeeds() {
    let agent = agent();
    let caller = Caller::new(host(&agent, &Sessions::default()), hosted("sandbox-1"));
    let caller = caller.as_user("user-1", "call-1").with_session("sandbox-1");
    assert_eq!(caller.say("hello", false).await.status, 200);
    assert_eq!(session(&agent, 0).id(), r#"["sandbox-1","user-1"]"#);
}

#[tokio::test]
async fn test_missing_message_returns_400() {
    let caller = Caller::local(host(&agent(), &Sessions::default()));
    let reply = caller.send(&json!({"stream": false})).await;
    assert_eq!(reply.status, 400);
}

#[tokio::test]
async fn test_missing_message_streaming_returns_400() {
    let caller = Caller::local(host(&agent(), &Sessions::default()));
    let reply = caller.send(&json!({"stream": true})).await;
    assert_eq!(reply.status, 400);
    assert_eq!(reply.headers["content-type"], "application/json");
}

/// On your own machine a request always gets a session, so the case is one of the service.
#[tokio::test]
async fn test_partition_key_failure_returns_500() {
    let agent = agent();
    let caller = Caller::new(host(&agent, &Sessions::default()), hosted("sess-1"));
    let reply = caller.without_session().say("Hi", false).await;
    assert_eq!(reply.status, 500);
    assert_eq!(agent.requests().len(), 0);
}

#[tokio::test]
async fn test_hosted_missing_call_id_rejects_before_running_agent() {
    let agent = agent();
    let caller = Caller::new(host(&agent, &Sessions::default()), hosted("sess-1"));
    let caller = caller
        .with_session("sess-1")
        .with_header("x-agent-user-id", "user-1");
    assert_eq!(caller.say("Hi", false).await.status, 500);
    assert_eq!(agent.requests().len(), 0);
}

#[tokio::test]
async fn test_hosted_different_caller_session_rejects_before_running_agent() {
    let agent = agent();
    let caller = Caller::new(host(&agent, &Sessions::default()), hosted("sess-1"));
    let caller = caller
        .as_user("user-1", "call-1")
        .with_session("caller-session");
    assert_eq!(caller.say("Hi", false).await.status, 500);
    assert_eq!(agent.requests().len(), 0);
}

#[tokio::test]
async fn test_non_streaming_returns_agent_text() {
    let agent = ActingAgent::saying("Hello!");
    let caller = Caller::local(host(&agent, &Sessions::default())).with_session("sess-1");
    assert_eq!(caller.say("Hi", false).await.text(), "Hello!");
    assert_eq!(agent.inputs(), [["Hi"]]);
    assert_eq!(agent.requests()[0].delivery, Delivery::Whole);
    assert_eq!(session(&agent, 0).id(), "sess-1");
}

#[tokio::test]
async fn test_streaming_yields_update_text() {
    let agent = ActingAgent::streaming(&["Hel", "lo", "!"]);
    let caller = Caller::local(host(&agent, &Sessions::default())).with_session("sess-1");
    let reply = caller.say("Hi", true).await;
    let events = [delta("Hel"), delta("lo"), delta("!"), done("sess-1")];
    assert_eq!(reply.events(), events);
    assert_eq!(agent.inputs(), [["Hi"]]);
    assert_eq!(agent.requests()[0].delivery, Delivery::Streamed);
}

#[tokio::test]
async fn test_reusing_session_restores_identifier() {
    for (is_stream, is_hosted) in [(false, false), (false, true), (true, false), (true, true)] {
        let agent = agent();
        let sessions = Sessions::default();
        let host = host(&agent, &sessions);
        let caller = if is_hosted {
            Caller::new(host, hosted("sess-1")).as_user("user-1", "call-1")
        } else {
            Caller::local(host)
        };
        let caller = caller.with_session("sess-1");
        for _ in 0..2 {
            assert_eq!(caller.say("Hi", is_stream).await.text(), "ok");
        }
        let expected = if is_hosted {
            r#"["sess-1","user-1"]"#
        } else {
            "sess-1"
        };
        assert_eq!(session(&agent, 0).id(), expected);
        assert_eq!(session(&agent, 1).id(), expected);
        // The second run got the saved session and no new one.
        assert_eq!(session(&agent, 1).get::<u64>("runs").unwrap(), Some(2));
        assert_eq!(session(&agent, 0).get::<u64>("runs").unwrap(), Some(1));
    }
}

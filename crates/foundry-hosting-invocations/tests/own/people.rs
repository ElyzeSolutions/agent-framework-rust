//! One person never reaches something of another.

use std::sync::{Arc, Mutex};

use agent_framework_core::types::{AgentResponse, Content};
use agent_framework_core::{Agent, AgentInfo, AgentStream, RunRequest};
use agent_framework_foundry::toolbox::HostedRequest;
use agent_framework_foundry_hosting::{MemoryStateStores, RequestContext};
use agent_framework_testkit::{Logs, ScriptedAgent};
use serde_json::json;

use super::container;
use crate::support::tools::{Executed, agent, call, careful, script};
use crate::support::{Caller, hosted};

#[tokio::test]
async fn nobody_answers_the_question_of_another_person() {
    let (executed, state) = (Executed::default(), MemoryStateStores::new());
    let first = vec![call("delete_file", "call-1", "/tmp/a")];
    let client = script([first, vec![Content::text("Deleted.")]]);
    let agent = agent(&client, vec![careful("delete_file", &executed)]);
    let owner = Caller::hosted(container(agent, &state)).with_session("sandbox-1");
    let paused = owner.say("delete", false).await;
    // The same sandbox with another user, and the same user with another sandbox.
    let others = [
        owner.as_user("user-2", "call-2"),
        owner.with_session("sandbox-2"),
    ];
    for other in others {
        let refused = other.decide(&paused, true, false).await;
        assert_eq!(refused.failure().1, "invalid_agent_turn");
        assert_eq!(executed.all().len(), 0);
    }
    assert_eq!(client.calls(), 1);
    assert_eq!(owner.decide(&paused, true, false).await.text(), "Deleted.");
    assert_eq!(executed.all().len(), 1);
}

/// A body and a query can say everything. Only the headers of the service count.
#[tokio::test]
async fn a_body_cannot_name_the_user() {
    let agent = ScriptedAgent::saying("ok");
    let state = MemoryStateStores::new();
    let caller = Caller::hosted(container(agent.clone(), &state));
    let caller = caller.with_session("sandbox-1&user_id=user-2");
    let body = json!({"messages": "hello", "user_id": "user-2", "session": {"id": "x"}});
    caller.send(&body).await.text();
    let session = agent.requests()[0].session.clone().unwrap();
    assert_eq!(session.id(), r#"["sandbox-1","user-1"]"#);
}

/// Nobody can say which of two headers the service wrote.
#[tokio::test]
async fn a_second_user_header_is_refused() {
    let agent = ScriptedAgent::saying("ok");
    let host = container(agent.clone(), &MemoryStateStores::new());
    let server = agent_framework_foundry_hosting::FoundryServer::from(hosted("")).with(host);
    let request = http::Request::post("/invocations?agent_session_id=sandbox-1")
        .header("x-agent-user-id", "user-1")
        .header("x-agent-user-id", "user-2")
        .header("x-agent-foundry-call-id", "call-1")
        .body(axum::body::Body::from(r#"{"messages":"hello"}"#))
        .unwrap();
    let router = server.unwrap().into_router();
    let response = tower::ServiceExt::oneshot(router, request).await.unwrap();
    assert_eq!(response.status(), 400);
    assert_eq!(agent.requests().len(), 0);
}

/// Keeps what a tool would find in the values of the run.
struct Curious(AgentInfo, Arc<Mutex<Vec<(RequestContext, HostedRequest)>>>);

impl Agent for Curious {
    fn info(&self) -> &AgentInfo {
        &self.0
    }

    fn respond(&self, request: RunRequest) -> AgentStream {
        let context = request.values.get::<RequestContext>().unwrap().clone();
        let hosted = request.values.get::<HostedRequest>().unwrap().clone();
        self.1.lock().unwrap().push((context, hosted));
        AgentStream::from_response(AgentResponse::default())
    }
}

#[tokio::test]
async fn a_tool_knows_who_asks() {
    let seen = Arc::default();
    let agent = Curious(AgentInfo::default(), Arc::clone(&seen));
    let caller = Caller::hosted(container(agent, &MemoryStateStores::new()));
    let caller = caller
        .with_session("sandbox-1")
        .with_header("x-client-color", "blue");
    caller.say("hello", true).await.text();
    let seen = seen.lock().unwrap();
    let (context, hosted) = &seen[0];
    assert_eq!(context.user_id.as_deref(), Some("user-1"));
    assert_eq!(context.session_id.as_deref(), Some("sandbox-1"));
    assert_eq!(context.client_headers["x-client-color"], "blue");
    assert_eq!(hosted.user_id.as_deref(), Some("user-1"));
    assert_eq!(hosted.call_id.as_deref(), Some("call-1"));
}

#[tokio::test]
async fn the_log_has_nothing_of_a_person() {
    let logs = Logs::start();
    let (executed, state) = (Executed::default(), MemoryStateStores::new());
    let first = vec![call("delete_file", "call-1", "/secret/path")];
    let client = script([first, vec![Content::text("secret answer")]]);
    let agent = agent(&client, vec![careful("delete_file", &executed)]);
    let caller = Caller::hosted(container(agent, &state)).with_session("secret-sandbox");
    let caller = caller.as_user("secret-user", "secret-call");
    let paused = caller.say("secret question", true).await;
    caller.decide(&paused, true, true).await.text();
    caller.decide(&paused, true, true).await.failure();
    caller
        .send(&json!({"messages": {"secret": 1}, "secret\nfield": 1}))
        .await
        .failure();
    caller
        .without_session()
        .say("secret question", true)
        .await
        .failure();
    let logs = logs.texts().join("\n");
    let logs = logs.replace("secret\\nfield", "");
    assert!(!logs.contains("secret"), "{logs}");
}

//! `HostedUserIdTests.cs`: a session belongs to the user of its first turn.

use std::sync::Arc;

use agent_framework_core::Session;
use agent_framework_foundry_hosting::hosted_user_id;
use agent_framework_testkit::ActingAgent;
use serde_json::json;

use crate::support::approvals::TALK;
use crate::support::sessions::Sessions;
use crate::support::{Caller, Reply, host, says};

/// The name of a session of this user in the store.
fn name(user: &str) -> String {
    format!("sandbox=sandbox-1|user={user}|{TALK}")
}

/// A host in the service whose store the test can change.
fn talk() -> (ActingAgent, Caller, Sessions) {
    let (agent, sessions) = (says("hi"), Sessions::default());
    let host = host(&agent).sessions(Arc::new(sessions.clone()));
    (agent, Caller::hosted(host), sessions)
}

async fn say(caller: &Caller) -> Reply {
    let more = json!({"conversation": TALK});
    caller.say_with("Hello", false, more).await
}

/// The user of the session in the last run.
fn user(agent: &ActingAgent) -> Option<String> {
    let request = agent.requests().pop().unwrap();
    hosted_user_id(&request.session.unwrap())
}

#[tokio::test]
async fn handler_fresh_session_applies_user_identity_from_platform_context_async() {
    let (agent, caller, sessions) = talk();
    say(&caller).await.complete();
    assert_eq!(user(&agent).as_deref(), Some("user-1"));
    let saved = sessions.get(&name("user-1")).unwrap();
    assert_eq!(hosted_user_id(&saved).as_deref(), Some("user-1"));
}

#[tokio::test]
async fn handler_null_keys_from_provider_not_hosted_succeeds_without_context_async() {
    let agent = says("hi");
    say(&Caller::local(host(&agent))).await.complete();
    assert_eq!(user(&agent), None);
}

#[tokio::test]
async fn handler_resume_session_matching_keys_passes_async() {
    let (agent, caller, _) = talk();
    for _ in 0..2 {
        say(&caller).await.complete();
        assert_eq!(user(&agent).as_deref(), Some("user-1"));
    }
    assert_eq!(agent.requests().len(), 2);
}

/// A store of the program gives the session of one user to another one. Who asks only learns that there is no such session.
#[tokio::test]
async fn handler_resume_session_mismatched_user_id_returns403_async() {
    let (agent, caller, sessions) = talk();
    say(&caller).await.complete();
    let foreign = sessions.get(&name("user-1")).unwrap();
    sessions.put(&name("bob"), &foreign);
    let saves = sessions.saved().len();
    let reply = say(&caller.as_user("bob")).await;
    reply.assert_wrong("Cannot find an existing agent session.");
    assert!(!reply.body.contains("user-1"));
    assert_eq!(agent.requests().len(), 1);
    assert_eq!(sessions.saved().len(), saves);
}

#[tokio::test]
async fn handler_resume_session_without_prior_context_stamps_as_fresh_async() {
    let (agent, caller, sessions) = talk();
    sessions.put(&name("user-1"), &Session::new());
    say(&caller).await.complete();
    assert_eq!(user(&agent).as_deref(), Some("user-1"));
}

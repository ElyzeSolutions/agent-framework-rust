//! `FoundryHostedRequestTests.cs`: the id of the hosted session, from the answer to the session and back.

use agent_framework_core::types::ErrorKind;
use agent_framework_core::{AgentExt as _, ChatOptions, Session};
use agent_framework_foundry::agent::{HOSTED_SESSION_KEY, HostedSession, USER_IDENTITY_KEY};
use serde_json::{Value, json};

use crate::agents::{Script, answered};
use crate::requests::{open, run};

fn handle(session: &Session) -> Option<Value> {
    session.get(HOSTED_SESSION_KEY).unwrap()
}

#[test]
fn end_to_end_service_managed_captures_hosted_session_id_onto_session_async() {
    let made = json!({"id": "caresp_1", "agent_session_id": "sess-created"});
    let service = Script::new([
        answered("a", made),
        answered("b", json!({"id": "caresp_2"})),
    ]);
    let agent = service.agent();
    let session = Session::new();
    run(async {
        agent.run("hi").session(&session).await.unwrap();
        assert_eq!(handle(&session), Some(json!("sess-created")));
        agent.run("hi").session(&session).await.unwrap();
    });
    let [first, second] = <[_; 2]>::try_from(service.bodies()).unwrap();
    assert_eq!(first.get("agent_session_id"), None);
    assert_eq!(second["agent_session_id"], "sess-created");
}

#[test]
fn end_to_end_pinned_hosted_session_id_matching_response_keeps_sticky_async() {
    for fields in [json!({"agent_session_id": "sess-pinned"}), json!({})] {
        let service = Script::new([answered("a", fields)]);
        let session = Session::new();
        session.set(HOSTED_SESSION_KEY, json!("sess-pinned"));
        run(async { service.agent().run("hi").session(&session).await }).unwrap();
        assert_eq!(handle(&session), Some(json!("sess-pinned")));
        assert_eq!(service.bodies()[0]["agent_session_id"], "sess-pinned");
    }
}

#[test]
fn reused_run_options_does_not_stack_raw_representation_factories_async() {
    let answers = [answered("a", json!({})), answered("b", json!({}))];
    let service = Script::new(answers);
    let agent = service.agent();
    let options: ChatOptions = open(json!({"extra_body": {"custom": "value"}}));
    let before = options.extra.clone();
    let pinned = Session::new();
    pinned.set(HOSTED_SESSION_KEY, json!("sess-shared"));
    run(async {
        for session in [&pinned, &Session::new()] {
            let run = agent.run("hi").session(session).options(options.clone());
            run.await.unwrap();
        }
    });
    assert_eq!(options.extra, before);
    let [first, second] = <[_; 2]>::try_from(service.bodies()).unwrap();
    assert_eq!(first["agent_session_id"], "sess-shared");
    assert_eq!(first["custom"], "value");
    assert_eq!(second.get("agent_session_id"), None);
    assert_eq!(second["custom"], "value");
}

const HEADER: &str = "x-ms-user-identity";

fn text(session: &Session, key: &str) -> Option<Value> {
    session.get(key).unwrap()
}

fn full() -> HostedSession {
    HostedSession {
        handle: Some("sess-1".to_owned()),
        conversation_id: Some("conv-1".to_owned()),
        user_identity: Some("alice".to_owned()),
    }
}

fn of_user(user: &str) -> HostedSession {
    HostedSession {
        user_identity: Some(user.to_owned()),
        ..HostedSession::default()
    }
}

/// The user of each request.
fn users(service: &Script) -> Vec<Option<String>> {
    let requests = service.requests();
    let users = requests.iter().map(|it| it.headers.get(HEADER));
    users
        .map(|it| it.map(|it| it.to_str().unwrap().to_owned()))
        .collect()
}

fn is_full(session: &Session) {
    assert_eq!(handle(session), Some(json!("sess-1")));
    assert_eq!(session.service_id(), Some(json!("conv-1")));
    assert_eq!(text(session, USER_IDENTITY_KEY), Some(json!("alice")));
}

#[test]
fn create_foundry_hosted_agent_session_async_pins_hosted_conversation_and_user_identity_async() {
    is_full(&full().start().unwrap());
}

#[test]
fn create_foundry_hosted_agent_session_async_without_bindings_leaves_all_empty_async() {
    let session = HostedSession::default().start().unwrap();
    assert_eq!(handle(&session), None);
    assert_eq!(session.service_id(), None);
    assert_eq!(text(&session, USER_IDENTITY_KEY), None);
}

#[test]
fn user_identity_round_trips_with_session_serialization_async() {
    let saved = serde_json::to_string(&full().start().unwrap()).unwrap();
    let restored: Session = serde_json::from_str(&saved).unwrap();
    is_full(&restored);
    let service = Script::new([answered("a", json!({}))]);
    run(async { service.agent().run("hi").session(&restored).await }).unwrap();
    assert_eq!(users(&service), [Some("alice".to_owned())]);
}

#[test]
fn create_foundry_hosted_agent_session_async_whitespace_hosted_id_throws_async() {
    let binding = HostedSession {
        handle: Some("   ".to_owned()),
        ..HostedSession::default()
    };
    assert_eq!(binding.start().unwrap_err().kind(), ErrorKind::InvalidValue);
}

#[test]
fn create_foundry_hosted_agent_session_async_whitespace_user_identity_throws_async() {
    let error = of_user("   ").start().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
}

const BAD: [&str; 3] = ["ali\0ce", "ali\rce", "ali\nce"];

#[test]
fn create_foundry_hosted_agent_session_async_prohibited_user_identity_character_throws_async() {
    for user in BAD {
        let session = Session::new();
        let error = of_user(user).bind(&session).unwrap_err();
        assert!(error.message().contains("user identity"), "{error}");
        assert!(!error.message().contains("ali"), "{error}");
        assert_eq!(text(&session, USER_IDENTITY_KEY), None);
    }
}

/// A saved session can hold a value that nobody checked.
#[test]
fn user_identity_policy_process_prohibited_user_identity_character_throws() {
    for user in BAD
        .map(Value::from)
        .into_iter()
        .chain([json!(""), json!(7)])
    {
        let service = Script::new([]);
        let session = Session::new();
        session.set(USER_IDENTITY_KEY, user);
        let answer = run(async { service.agent().run("hi").session(&session).await });
        let error = answer.unwrap_err();
        assert!(error.message().contains("user identity"), "{error}");
        assert_eq!(service.requests().len(), 0);
    }
}

#[test]
fn user_identity_session_value_is_used_across_runs_async() {
    let service = Script::new(["a", "b"].map(|text| answered(text, json!({}))));
    let agent = service.agent();
    let session = of_user("alice").start().unwrap();
    session.set(HOSTED_SESSION_KEY, json!("sess-shared"));
    run(async {
        for _ in 0..2 {
            agent.run("hi").session(&session).await.unwrap();
        }
    });
    let alice = || Some("alice".to_owned());
    assert_eq!(users(&service), [alice(), alice()]);
    assert_eq!(handle(&session), Some(json!("sess-shared")));
}

#[test]
fn user_identity_omitted_after_parent_clears_async_local_scope_async() {
    let service = Script::new(["a", "b"].map(|text| answered(text, json!({}))));
    let agent = service.agent();
    let session = of_user("alice").start().unwrap();
    run(async {
        agent.run("hi").session(&session).await.unwrap();
        agent.run("hi").session(&Session::new()).await.unwrap();
    });
    assert_eq!(users(&service), [Some("alice".to_owned()), None]);
}

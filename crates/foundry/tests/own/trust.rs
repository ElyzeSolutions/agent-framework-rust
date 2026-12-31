//! For whom a hosted agent works.

use agent_framework_core::{AgentExt as _, Session};
use agent_framework_foundry::agent::HostedSession;
use serde_json::json;

use crate::agents::{Script, answered, calls_function};
use crate::requests::run;

const HEADER: &str = "x-ms-user-identity";

fn of_user(user: &str) -> HostedSession {
    HostedSession {
        user_identity: Some(user.to_owned()),
        ..HostedSession::default()
    }
}

/// The program shares the session, so the service must know the person, or the call must fail.
#[test]
fn a_shared_session_does_not_lose_the_user_silently() {
    let inner = Script::new([answered("inner", json!({}))]);
    let mut call = calls_function(json!({}));
    call["output"][0]["arguments"] = json!(r#"{"task": "go"}"#);
    let outer = Script::new([call, answered("outer", json!({}))]);
    let tool = inner.agent().as_tool().name("my_func").shares_session();
    let session = of_user("alice").start().unwrap();
    let agent = outer.agent();
    let tool = tool.build().unwrap();
    run(async { agent.run("hi").session(&session).tool(tool).await }).unwrap();
    for request in inner.requests() {
        let user = request
            .headers
            .get(HEADER)
            .map(|user| user.to_str().unwrap());
        assert_eq!(user, Some("alice"));
    }
}

#[test]
fn a_new_user_does_not_get_the_sandbox_of_the_person_before() {
    let session = Session::new();
    let alice = HostedSession {
        handle: Some("sandbox-of-alice".to_owned()),
        conversation_id: Some("conversation-of-alice".to_owned()),
        ..of_user("alice")
    };
    alice.bind(&session).unwrap();
    let before = session.state().unwrap();
    let error = HostedSession {
        handle: Some("sandbox-of-ben".to_owned()),
        ..of_user("ben")
    };
    let error = error.bind(&session).unwrap_err();
    assert!(error.message().contains("another user"), "{error}");
    let shown = format!("{error:?}");
    assert!(
        !shown.contains("alice") && !shown.contains("ben"),
        "{shown}"
    );
    assert_eq!(session.state().unwrap(), before);
    // The same person can bind the session again.
    of_user("alice").bind(&session).unwrap();
    assert_eq!(session.state().unwrap(), before);
}

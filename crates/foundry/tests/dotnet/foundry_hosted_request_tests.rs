//! `FoundryHostedRequestTests.cs`: the id of the hosted session, from the answer to the session and back.

use agent_framework_core::{AgentExt as _, ChatOptions, Session};
use agent_framework_foundry::agent::HOSTED_SESSION_KEY;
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

//! For whom a hosted agent works.

use agent_framework_core::AgentExt as _;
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

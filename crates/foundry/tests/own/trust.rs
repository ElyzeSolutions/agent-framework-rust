//! For whom a hosted agent works, and where the token goes.

use agent_framework_core::{AgentExt as _, Environment, Session};
use agent_framework_foundry::FoundryEmbeddingClient;
use agent_framework_foundry::agent::HostedSession;
use serde_json::json;

use crate::agents::{Script, answered, calls_function};
use crate::foundry::own;
use crate::requests::{Service, run};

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
    let tool = inner.agent().to_tool().name("my_func").shares_session();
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

/// Where the program sends its token, and whether the switch for this machine is on.
#[test]
fn a_token_never_goes_out_without_encryption() {
    let secure = "https://demo.example.com/api/projects/demo";
    let here = [
        "http://localhost:8080/api/projects/demo",
        "HTTP://LOCALHOST/api/projects/demo",
        "http://127.0.0.1:8080/api/projects/demo",
        "http://[::1]:8080/api/projects/demo",
    ];
    let never = [
        "http://demo.example.com/api/projects/demo",
        "http://localhost.example.com/api/projects/demo",
        "http://10.0.0.1/api/projects/demo",
        "http://127.0.0.1.example.com/api/projects/demo",
        "ftp://localhost/api/projects/demo",
        "demo.example.com/api/projects/demo",
        "localhost",
    ];
    let project = |endpoint: &str, is_on| {
        let builder = own(&Service::new()).endpoint(endpoint);
        builder.allow_http_on_this_machine(is_on).build().is_ok()
    };
    // The models of a project have a client with its own address, and a key is as secret as a token.
    let models = |endpoint: &str, is_on| {
        let service = Service::new();
        let builder = FoundryEmbeddingClient::builder().environment(Environment::empty());
        let builder = builder.model("m").endpoint(endpoint).api_key("key");
        let builder = builder.connect_with(move |_| Ok(service.clone()));
        builder.allow_http_on_this_machine(is_on).build().is_ok()
    };
    for (name, builds) in [
        ("project", &project as &dyn Fn(&str, bool) -> bool),
        ("models", &models),
    ] {
        assert!(builds(secure, false), "{name}");
        for endpoint in here {
            assert!(!builds(endpoint, false), "{name}: {endpoint}");
            assert!(builds(endpoint, true), "{name}: {endpoint}");
        }
        for endpoint in never {
            assert!(!builds(endpoint, true), "{name}: {endpoint}");
        }
    }
}

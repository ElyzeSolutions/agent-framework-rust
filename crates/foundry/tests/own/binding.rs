//! The own address of an agent, and the user of a session.

use agent_framework_agent::SessionHistory;
use agent_framework_core::{Agent as _, AgentExt as _, History, Session};
use agent_framework_foundry::agent::{AgentEndpoint, HostedSession, USER_IDENTITY_KEY};
use agent_framework_foundry::tools::{OpenApi, OpenApiLogin};
use agent_framework_testkit::Logs;
use serde_json::{Value, json};

use crate::agents::{Script, answered, builder, calls_function, function};
use crate::foundry::{ENDPOINT, own, sent_tool};
use crate::requests::{Service, map, open, run};

const HEADER: &str = "x-ms-user-identity";

fn address(project: &str, name: &str) -> String {
    format!("{project}/agents/{name}/endpoint/protocols/openai")
}

fn of_user(user: &str) -> Session {
    let binding = HostedSession {
        user_identity: Some(user.to_owned()),
        ..HostedSession::default()
    };
    binding.start().unwrap()
}

#[test]
fn a_project_with_the_name_agents_is_found() {
    let project = "https://h.example.com/api/projects/agents";
    let found = AgentEndpoint::parse(&address(project, "a1")).unwrap();
    assert_eq!(
        (found.project.as_str(), found.agent.as_str()),
        (project, "a1")
    );
}

#[test]
fn a_name_cannot_lead_to_another_address() {
    for name in ["..", ".", "a%2Fb", "a b", "é", "a:b"] {
        AgentEndpoint::parse(&address(ENDPOINT, name)).unwrap_err();
    }
    for wrong in [
        "",
        "/",
        "é",
        "/agents/a/endpoint/protocols/openai",
        "https:///agents/a/endpoint/protocols/openai",
    ] {
        AgentEndpoint::parse(wrong).unwrap_err();
    }
}

/// Else the messages would go to another agent than the program says.
#[test]
fn the_address_of_an_agent_must_fit_the_project_and_the_name() {
    let project = own(&Service::new()).build().unwrap();
    let client = |address: String| builder().project(project.clone()).agent_endpoint(address);
    client(address(ENDPOINT, "a1")).build().unwrap();
    let other = "https://other.services.ai.azure.com/api/projects/demo";
    client(address(other, "a1")).build().unwrap_err();
    let named = client(address(ENDPOINT, "a1")).agent_name("a2");
    named.build().unwrap_err();
}

#[test]
fn each_model_call_of_a_run_has_the_user_of_the_session() {
    let answers = [calls_function(json!({})), answered("a", json!({}))];
    let service = Script::new(answers);
    let agent = service.agent();
    let session = of_user("Zoë");
    let logs = Logs::start();
    // The session wins over a header of the options.
    let options = open(json!({"extra_headers": {"X-MS-User-Identity": "mallory", "x-other": "1"}}));
    let answer = agent.run("hi").session(&session).options(options);
    run(async { answer.tool(function()).stream().finish().await }).unwrap();
    let requests = service.requests();
    assert_eq!(requests.len(), 2);
    for request in requests {
        let users: Vec<_> = request.headers.get_all(HEADER).iter().collect();
        assert_eq!(users.len(), 1);
        assert_eq!(users[0].as_bytes(), "Zoë".as_bytes());
        assert_eq!(request.headers["x-other"], "1");
        assert!(!format!("{:?}", request.headers).contains("Zo"));
        assert!(!String::from_utf8_lossy(&request.body).contains("Zo"));
    }
    assert!(logs.texts().iter().all(|text| !text.contains("Zo")));
}

/// The inner agent has a session of its own.
#[test]
fn an_agent_as_a_tool_does_not_get_the_user_of_the_outer_one() {
    let inner = Script::new([answered("inner", json!({}))]);
    let mut call = calls_function(json!({}));
    call["output"][0]["arguments"] = json!(r#"{"task": "go"}"#);
    let outer = Script::new([call, answered("outer", json!({}))]);
    let ask = inner.agent().to_tool().name("my_func").build().unwrap();
    let session = of_user("alice");
    let agent = outer.agent();
    run(async { agent.run("hi").session(&session).tool(ask).await }).unwrap();
    assert_eq!(outer.requests()[0].headers[HEADER], "alice");
    let request = &inner.requests()[0];
    assert_eq!(request.headers.get(HEADER), None);
}

#[test]
fn a_binding_shows_no_value() {
    let binding = HostedSession {
        handle: Some("secret-1".to_owned()),
        conversation_id: None,
        user_identity: Some("alice".to_owned()),
    };
    let text = format!("{binding:?}");
    assert!(
        !text.contains("secret-1") && !text.contains("alice"),
        "{text}"
    );
}

#[test]
fn a_binding_changes_only_what_it_has() {
    let session = of_user("alice");
    session.set_service_id(Some(json!("conv-1")));
    let binding = HostedSession {
        handle: Some("sess-1".to_owned()),
        ..HostedSession::default()
    };
    binding.bind(&session).unwrap();
    let user: Option<Value> = session.get(USER_IDENTITY_KEY).unwrap();
    assert_eq!(user, Some(json!("alice")));
    assert_eq!(session.service_id(), Some(json!("conv-1")));
}

#[test]
fn an_api_can_have_each_login() {
    let auth = |login| {
        let tool = OpenApi {
            name: "weather".to_owned(),
            spec: map(json!({"openapi": "3.0.0"})),
            login,
            default_params: vec!["key".to_owned()],
            ..OpenApi::default()
        };
        let mut tool = sent_tool(tool.into()).unwrap();
        assert_eq!(tool["openapi"]["default_params"], json!(["key"]));
        tool["openapi"]["auth"].take()
    };
    let scheme = json!({"project_connection_id": "c1"});
    assert_eq!(
        auth(OpenApiLogin::Connection("c1".to_owned())),
        json!({"type": "project_connection", "security_scheme": scheme})
    );
    assert_eq!(
        auth(OpenApiLogin::ManagedIdentity("api://a".to_owned())),
        json!({"type": "managed_identity", "security_scheme": {"audience": "api://a"}})
    );
}

/// A host asks for them, and it must not let a screen write the state of a provider.
#[test]
fn a_host_finds_the_keys_of_the_inner_agent() {
    let client = Script::new([]).client();
    let agent = client
        .as_agent(|agent| agent.provider(History::new(SessionHistory::new())))
        .unwrap();
    assert_eq!(agent.provider_keys(), ["in_memory"]);
    assert_eq!(agent.history_keys(), ["in_memory"]);
}

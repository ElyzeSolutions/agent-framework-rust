//! The other routes, and what a request can have.

use std::sync::Arc;

use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_foundry_hosting::{
    AgentSource, ExtraFields, FoundryServer, MemoryStateStores, ParsedAgentRequest,
};
use agent_framework_foundry_hosting_invocations::InvocationsHost;
use agent_framework_testkit::ScriptedAgent;
use serde_json::json;

use super::container;
use crate::support::{Caller, hosted, read};

fn agent() -> ScriptedAgent {
    ScriptedAgent::saying("ok")
}

#[tokio::test]
async fn nothing_can_be_read_or_stopped_later() {
    let caller = Caller::local(container(agent(), &MemoryStateStores::new()));
    let missing = [
        ("GET", "/invocations/one", "get_invocation not implemented"),
        (
            "POST",
            "/invocations/one/cancel",
            "cancel_invocation not implemented",
        ),
        (
            "GET",
            "/invocations/docs/openapi.json",
            "No OpenAPI spec registered",
        ),
        (
            "GET",
            "/invocations/docs/asyncapi.json",
            "No AsyncAPI (JSON) spec registered",
        ),
        (
            "GET",
            "/invocations/docs/asyncapi.yaml",
            "No AsyncAPI (YAML) spec registered",
        ),
    ];
    for (method, path, text) in missing {
        let reply = read(caller.ask(method, path, "").await).await;
        assert_eq!(reply.status, 404);
        let error = json!({"code": "not_found", "message": text});
        assert_eq!(reply.json(), json!({"error": error}));
    }
}

#[tokio::test]
async fn the_description_of_the_api_is_the_one_of_the_program() {
    let description = json!({"openapi": "3.1.0", "paths": {}});
    let host = container(agent(), &MemoryStateStores::new()).openapi(description.clone());
    let response = Caller::local(host)
        .ask("GET", "/invocations/docs/openapi.json", "")
        .await;
    assert_eq!(read(response).await.json(), description);
}

/// Each answer has the id of the call, also an error. An id that could write into a log gets another one.
#[tokio::test]
async fn an_answer_names_its_call() {
    let caller = Caller::local(container(agent(), &MemoryStateStores::new()));
    let named = caller.with_header("x-agent-invocation-id", "my-call");
    for body in [json!({"messages": "hello"}), json!({})] {
        assert_eq!(
            named.send(&body).await.headers["x-agent-invocation-id"],
            "my-call"
        );
        let long = "x".repeat(300);
        for wrong in ["a b", "é", "", &long] {
            let caller = caller.with_header("x-agent-invocation-id", wrong);
            let reply = caller.send(&body).await;
            let id = reply.headers["x-agent-invocation-id"].to_str().unwrap();
            assert_eq!(id.len(), 36);
        }
    }
}

/// A name that a store or a log cannot take is never used.
#[tokio::test]
async fn a_strange_session_gets_a_new_name_or_an_error() {
    let long = "x".repeat(300);
    for id in ["a%2F..%2Fb", "a%0Ab", "%C3%A9", &long] {
        let agent = agent();
        let caller = Caller::local(container(agent.clone(), &MemoryStateStores::new()));
        let reply = caller.with_session(id).say("hello", false).await;
        assert_eq!(reply.text(), "ok");
        assert_eq!(reply.headers["x-agent-session-id"].len(), 36);
        let caller = Caller::hosted(container(agent.clone(), &MemoryStateStores::new()));
        let reply = caller.with_session(id).say("hello", false).await;
        assert_eq!(reply.failure().0, 500);
        assert_eq!(agent.requests().len(), 1);
    }
}

#[tokio::test]
async fn a_large_body_is_refused() {
    let agent = agent();
    let host = container(agent.clone(), &MemoryStateStores::new()).largest_body(100);
    let caller = Caller::local(host);
    let reply = caller.say(&"x".repeat(200), true).await;
    assert_eq!(reply.failure().0, 413);
    assert_eq!(caller.say("hello", false).await.text(), "ok");
    assert_eq!(agent.requests().len(), 1);
}

/// The values of a body that is only deep, or that has very many fields.
#[tokio::test]
async fn a_hostile_body_is_a_mistake_of_the_caller() {
    let host = container(agent(), &MemoryStateStores::new()).extra_fields(ExtraFields::Refuse);
    let caller = Caller::local(host);
    let deep = format!("{}{}", "[".repeat(100_000), "]".repeat(100_000));
    let fields: Vec<String> = (0..10_000).map(|it| format!("\"f{it}\":1")).collect();
    let many = format!("{{\"messages\":\"hi\",{}}}", fields.join(","));
    for body in [deep, many, "\u{0}".to_owned(), String::new()] {
        let response = caller.ask("POST", "/invocations", body).await;
        let reply = read(response).await;
        assert_eq!(reply.failure().0, 400);
        assert!(reply.body.len() < 2_000);
    }
}

/// A parser of the program can look at the headers, and its own errors stay in the log.
#[tokio::test]
async fn a_parser_sees_the_request() {
    let host = container(agent(), &MemoryStateStores::new()).parse_input(|request| async move {
        let text = request.headers.get("x-client-text");
        let text = text.and_then(|text| text.to_str().ok());
        let missing = || Error::new(ErrorKind::InvalidValue, "private");
        let text = text.ok_or_else(missing)?;
        Ok(ParsedAgentRequest::new(text))
    });
    let caller = Caller::local(host);
    caller.send(&json!({})).await.assert_unprepared();
    let caller = caller.with_header("x-client-text", "hello");
    assert_eq!(caller.send(&json!({})).await.text(), "ok");
}

/// A host in the service needs a store that stays.
#[test]
fn the_service_needs_a_store() {
    let new = || InvocationsHost::new(AgentSource::new(agent()).unwrap());
    let error = FoundryServer::from(hosted("")).with(new()).unwrap_err();
    assert!(error.message().contains("InvocationsHost::state"));
    let host = new().state(Arc::new(MemoryStateStores::new()));
    assert!(FoundryServer::from(hosted("")).with(host).is_ok());
}

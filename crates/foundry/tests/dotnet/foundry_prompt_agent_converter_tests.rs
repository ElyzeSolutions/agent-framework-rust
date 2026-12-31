//! `FoundryPromptAgentConverterTests.cs`: definitions from an agent of the program and from one of the project.

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{ErrorKind, Result};
use agent_framework_core::{ChatOptions, Tool};
use agent_framework_foundry::definition::FoundryAgentDefinition;
use agent_framework_foundry::to_prompt_agent;
use agent_framework_foundry::tools::WebSearch;
use agent_framework_transport::ServiceError;
use http::{Method, StatusCode};
use serde_json::{Value, json};

use crate::agents::{agent_of, function, named};
use crate::foundry::client;
use crate::requests::{Service, run};

/// A version of an agent as the project gives it.
fn version(number: &str, model: &str) -> Value {
    json!({
        "object": "agent.version",
        "id": format!("test-agent:{number}"),
        "name": "test-agent",
        "version": number,
        "definition": {"kind": "prompt", "model": model, "instructions": "Be kind.", "harness": {"kind": "new"}},
    })
}

fn newest() -> Value {
    json!({"object": "agent", "name": "test-agent", "versions": {"latest": version("7", "gpt-latest")}})
}

/// The definition of an agent of the project, and the one request for it.
fn read(service: &Service, pinned: Option<&str>) -> (Result<FoundryAgentDefinition>, String) {
    let mut client = named(service);
    if let Some(version) = pinned {
        client = client.agent_version(version);
    }
    let client = client.build().unwrap();
    let found = run(client.definition());
    let request = service.request();
    assert_eq!(request.method, Method::GET);
    (found, request.path)
}

#[test]
fn to_prompt_agent_async_foundry_agent_foundry_chat_client_in_mode3_throws_invalid_operation_exception_async()
 {
    let agent = agent_of(&Service::new());
    let error = to_prompt_agent(agent.chat_agent()).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    let text = error.message();
    assert!(text.contains("client is a FoundryChatClient"), "{text}");
    assert!(text.contains("FoundryAgentClient::definition"), "{text}");
}

#[test]
fn to_prompt_agent_async_chat_client_agent_mode1_multiple_tools_mixed_converts_all_in_order_async()
{
    let tools = [function(), Tool::from(WebSearch::default())];
    let agent = ChatAgent::builder(client()).tools(tools).build().unwrap();
    let found = to_prompt_agent(&agent).unwrap();
    let kinds: Vec<_> = found.tools().iter().map(|tool| &tool["type"]).collect();
    assert_eq!(kinds, ["function", "web_search"]);
}

#[test]
fn to_prompt_agent_async_foundry_agent_honors_cancellation_async() {
    let service = Service::with(StatusCode::OK, &newest());
    let client = named(&service).build().unwrap();
    // Nothing is sent before the first poll, and a dropped future sends nothing.
    drop(client.definition());
    assert_eq!(service.requests().len(), 0);
}

#[test]
fn to_prompt_agent_async_foundry_agent_mode2_agent_version_returns_cached_definition_async() {
    let service = Service::with(StatusCode::OK, &version("2", "gpt-pinned"));
    let project = crate::foundry::given(&service);
    let found = run(project.agent_version("test-agent", Some("2"))).unwrap();
    // Also what this crate does not know stays in it.
    let expected = version("2", "gpt-pinned")["definition"].take();
    assert_eq!(Value::from(found.definition.to_json().clone()), expected);
    assert_eq!((&*found.name, &*found.version), ("test-agent", "2"));
}

#[test]
fn to_prompt_agent_async_foundry_agent_mode2_agent_record_returns_latest_version_definition_async()
{
    let service = Service::with(StatusCode::OK, &newest());
    let project = crate::foundry::given(&service);
    let found = run(project.agent_version("test-agent", None)).unwrap();
    assert_eq!(found.version, "7");
    assert_eq!(found.definition.model(), Some("gpt-latest"));
}

#[test]
fn to_prompt_agent_async_foundry_agent_mode2_prompt_agent_only_fetches_latest_version_async() {
    let (found, path) = read(&Service::with(StatusCode::OK, &newest()), None);
    assert_eq!(path, "agents/test-agent?api-version=v1");
    let found = found.unwrap();
    assert_eq!(found.model(), Some("gpt-latest"));
    assert_eq!(found.instructions(), Some("Be kind."));
}

#[test]
fn to_prompt_agent_async_foundry_agent_mode2_prompt_agent_only_pinned_version_fetches_pinned_version_async()
 {
    let service = Service::with(StatusCode::OK, &version("2", "gpt-pinned"));
    let (found, path) = read(&service, Some("2"));
    assert_eq!(path, "agents/test-agent/versions/2?api-version=v1");
    assert_eq!(found.unwrap().model(), Some("gpt-pinned"));
}

#[test]
fn to_prompt_agent_async_foundry_agent_mode2_prompt_agent_only_unpinned_version_keyword_fetches_latest_async()
 {
    for word in ["latest", "LATEST", " latest "] {
        let (found, path) = read(&Service::with(StatusCode::OK, &newest()), Some(word));
        assert_eq!(path, "agents/test-agent?api-version=v1");
        assert_eq!(found.unwrap().model(), Some("gpt-latest"));
    }
}

#[test]
fn to_prompt_agent_async_foundry_agent_mode2_prompt_agent_only_server_returns_error_propagates_exception_async()
 {
    let answer = json!({"error": {"code": "NotFound"}});
    let (found, _) = read(&Service::with(StatusCode::NOT_FOUND, &answer), None);
    let error = found.unwrap_err();
    let cause = error.downcast_ref::<ServiceError>().unwrap();
    assert_eq!(cause.status, Some(StatusCode::NOT_FOUND));
}

/// An agent of the program gives the same definition with any way to say its instructions.
#[test]
fn both_extensions_produce_equivalent_definitions_for_equivalent_inputs_async() {
    let options = ChatOptions {
        model: Some("test-model".to_owned()),
        instructions: Some("Be helpful.".into()),
        ..ChatOptions::default()
    };
    let one = ChatAgent::builder(client()).instructions("Be helpful.");
    let other = ChatAgent::builder(client()).options(&options);
    let [one, other] = [one, other].map(|it| to_prompt_agent(&it.build().unwrap()).unwrap());
    assert_eq!(one, other);
}

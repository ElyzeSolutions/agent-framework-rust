use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::ErrorKind;
use agent_framework_core::{Agent as _, AgentExt as _, ChatContext, MiddlewareSet, from_fn};
use agent_framework_foundry::FoundryAgent;
use http::{HeaderMap, HeaderValue, StatusCode};
use serde_json::json;

use crate::agents::{Script, agent_client, agent_of, answered, function, named};
use crate::foundry::client_of;
use crate::requests::{Service, run};

fn sent_header(is_preview: bool) {
    let service = Service::new();
    let mut headers = HeaderMap::new();
    let value = HeaderValue::from_static("user-1");
    headers.insert("x-ms-user-isolation-key", value);
    let client = named(&service).allow_preview(is_preview).headers(headers);
    let agent = client.build().unwrap().as_agent(|agent| agent).unwrap();
    run(async { agent.run("hi").await }).unwrap();
    assert_eq!(
        service.request().headers["x-ms-user-isolation-key"],
        "user-1"
    );
}

fn timeout_of(timeout: Option<Duration>) -> Option<Duration> {
    let service = Service::new();
    let mut client = named(&service);
    if let Some(timeout) = timeout {
        client = client.timeout(timeout);
    }
    let agent = client.build().unwrap().as_agent(|agent| agent).unwrap();
    run(async { agent.run("hi").await }).unwrap();
    service.request().call.idle_timeout
}

#[test]
fn test_agent_accepts_raw_foundry_agent_chat_client() {
    let service = Service::new();
    let agent = ChatAgent::builder(agent_client(&service)).instructions("test agent");
    let agent = agent.build().unwrap();
    run(async { agent.run("hi").await }).unwrap();
    assert_eq!(service.body()["instructions"], "test agent");
    assert_eq!(service.body()["agent_reference"]["name"], "test-agent");
}

#[test]
fn test_raw_foundry_agent_chat_client_as_agent_preserves_client_type() {
    let service = Service::new();
    let client = named(&service).agent_version("1.0").build().unwrap();
    let agent: FoundryAgent = client
        .as_agent(|agent| agent.instructions("You are helpful."))
        .unwrap();
    assert_eq!(agent.info().name.as_deref(), Some("test-agent"));
    assert_eq!(agent.client().agent_name(), "test-agent");
    assert_eq!(agent.client().agent_version(), Some("1.0"));
    let agent = client.as_agent(|agent| agent.name("display-name")).unwrap();
    assert_eq!(agent.info().name.as_deref(), Some("display-name"));
    assert_eq!(agent.client().agent_name(), "test-agent");
    // It speaks over the connection of the client.
    run(async { agent.run("hi").await }).unwrap();
    assert_eq!(service.requests().len(), 1);
}

#[test]
fn test_raw_foundry_agent_init_creates_client() {
    let client = named(&Service::new()).agent_version("1.0").build();
    let agent = client.unwrap().as_agent(|agent| agent).unwrap();
    assert_eq!(agent.client().agent_name(), "test-agent");
    let info = agent.chat_agent().client().info().clone();
    assert_eq!(info.provider, "azure.ai.foundry");
}

#[test]
fn test_raw_foundry_agent_init_passes_default_headers_to_client() {
    sent_header(false);
}

#[test]
fn test_foundry_agent_init_passes_default_headers_to_client() {
    sent_header(true);
}

#[test]
fn test_foundry_agent_init_propagates_timeout_to_openai_client() {
    let timeout = Some(Duration::from_secs(90));
    assert_eq!(timeout_of(timeout), timeout);
}

#[test]
fn test_foundry_agent_init_timeout_none_leaves_client_default() {
    assert_eq!(timeout_of(None), None);
}

#[test]
fn test_raw_foundry_agent_init_with_function_tools() {
    let client = agent_client(&Service::new());
    let agent = client.as_agent(|agent| agent.tools(function())).unwrap();
    let options = agent.chat_agent().options();
    assert_eq!(options.tools[0].name(), "my_func");
}

#[test]
fn test_foundry_agent_init() {
    let client = named(&Service::new()).agent_version("1.0").build();
    let agent = client.unwrap().as_agent(|agent| agent).unwrap();
    assert_eq!(agent.client().agent_name(), "test-agent");
    assert_eq!(agent.client().agent_version(), Some("1.0"));
}

#[test]
fn test_foundry_agent_init_with_middleware() {
    let count = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&count);
    let middleware =
        MiddlewareSet::new().with_chat(from_fn(move |context: &mut ChatContext, next| {
            seen.fetch_add(1, Ordering::Relaxed);
            Box::pin(async move { next.run(context).await })
        }));
    let client = agent_client(&Service::new());
    let agent = client.as_agent(|agent| agent.middleware(middleware));
    run(async { agent.unwrap().run("hi").await }).unwrap();
    assert_eq!(count.load(Ordering::Relaxed), 1);
}

#[test]
fn test_foundry_agent_configure_azure_monitor_resource_not_found() {
    let service = Service::with(StatusCode::OK, &json!({"value": []}));
    let agent = agent_of(&service);
    let found = run(agent.client().project().application_insights());
    assert_eq!(found.unwrap(), None);
    assert_eq!(service.requests().len(), 1);
}

#[test]
fn test_foundry_agent_create_conversation_returns_agent_session() {
    let service = Script::new([json!({"id": "conv_123"}), answered("hi", json!({}))]);
    let agent = service.agent();
    let session = run(agent.create_conversation()).unwrap();
    assert_eq!(session.service_id(), Some(json!("conv_123")));
    run(async { agent.run("hi").session(&session).await }).unwrap();
    let requests = service.requests();
    assert_eq!(requests[0].path, "openai/v1/conversations");
    assert_eq!(service.bodies()[0], json!({}));
    assert_eq!(service.bodies()[1]["conversation"], "conv_123");
    let service = Script::new([json!({"object": "conversation"})]);
    let error = run(service.agent().create_conversation()).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
    // The client of a model has no such conversation.
    assert_eq!(client_of(&Service::new()).model(), "test-model");
}

#[test]
fn test_foundry_agent_create_conversation_accepts_local_session_id() {
    let service = Script::new([json!({"id": "conv_123"})]);
    let session = service.agent();
    let session = run(session.create_conversation_with_id("local-session")).unwrap();
    assert_eq!(session.id(), "local-session");
    assert_eq!(session.service_id(), Some(json!("conv_123")));
}

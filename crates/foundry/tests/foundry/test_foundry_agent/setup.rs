use std::time::Duration;

use agent_framework_core::telemetry::FreshProcess;
use agent_framework_core::types::ErrorKind;
use agent_framework_core::{ChatClient as _, ChatOptions};
use agent_framework_foundry::agent::{HOSTED_SESSION_KEY, USER_IDENTITY_KEY};
use http::{HeaderMap, HeaderValue};

use crate::agents::{agent_client, builder, named};
use crate::foundry::{ENDPOINT, Tokens, given, send};
use crate::requests::{Service, hello};

/// The keys of a session that nobody outside of the program may set.
const KEYS: [&str; 2] = [HOSTED_SESSION_KEY, USER_IDENTITY_KEY];

fn header(service: &Service, name: &str) -> String {
    let request = service.request();
    let value = request.headers.get(name).expect("the header");
    value.to_str().unwrap().to_owned()
}

#[test]
fn test_raw_foundry_agent_chat_client_does_not_mark_openai_feature() {
    let service = Service::new();
    let process = FreshProcess::start();
    let project = crate::foundry::own(&service).build().unwrap();
    let client = builder().project(project).agent_name("test-agent");
    send(&client.build().unwrap(), hello(ChatOptions::default())).unwrap();
    // Only the bit 49 is set.
    assert_eq!(process.token().as_deref(), Some("v1.2000000000000"));
}

#[test]
fn test_raw_foundry_agent_chat_client_init_requires_agent_name() {
    let error = builder().project(given(&Service::new())).build();
    let error = error.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert_eq!(
        error.message(),
        "Agent name is required. Set via 'agent_name' parameter or 'FOUNDRY_AGENT_NAME' environment variable."
    );
}

#[test]
fn test_raw_foundry_agent_chat_client_init_with_agent_name() {
    let service = Service::new();
    let client = named(&service).agent_version("1.0").build().unwrap();
    assert_eq!(client.agent_name(), "test-agent");
    assert_eq!(client.agent_version(), Some("1.0"));
    send(&client, hello(ChatOptions::default())).unwrap();
    assert_eq!(service.request().path, "openai/v1/responses");
}

#[test]
fn test_raw_foundry_agent_chat_client_creates_project_client_with_feature_policy() {
    let _process = FreshProcess::start();
    let service = Service::new();
    let seen = service.clone();
    let client = builder()
        .project_endpoint(ENDPOINT)
        .credential(Tokens::default())
        .agent_name("test-agent")
        .connect_with(move |_| Ok(seen.clone()))
        .build()
        .unwrap();
    assert_eq!(client.project().endpoint(), Some(ENDPOINT));
    send(&client, hello(ChatOptions::default())).unwrap();
    assert!(header(&service, "user-agent").ends_with("(feat=v1.2000000000000)"));
    assert_eq!(header(&service, "authorization"), "Bearer secret-1");
}

#[test]
fn test_raw_foundry_agent_chat_client_init_passes_agent_name_when_preview_enabled() {
    let service = Service::new();
    let mut headers = HeaderMap::new();
    headers.insert("x-test", HeaderValue::from_static("1"));
    let client = builder()
        .project(given(&service))
        .agent_name("hosted-agent")
        .allow_preview(true)
        .headers(headers)
        .build()
        .unwrap();
    assert_eq!(client.agent_name(), "hosted-agent");
    send(&client, hello(ChatOptions::default())).unwrap();
    assert_eq!(
        service.request().path,
        "agents/hosted-agent/endpoint/protocols/openai/responses?api-version=v1"
    );
    assert_eq!(header(&service, "x-test"), "1");
}

fn timeout_of(timeout: Option<Duration>, is_preview: bool) -> Option<Duration> {
    let service = Service::new();
    let mut client = named(&service).allow_preview(is_preview);
    if let Some(timeout) = timeout {
        client = client.timeout(timeout);
    }
    send(&client.build().unwrap(), hello(ChatOptions::default())).unwrap();
    service.request().call.idle_timeout
}

#[test]
fn test_raw_foundry_agent_chat_client_init_applies_timeout_to_openai_client() {
    let timeout = Some(Duration::from_mins(1));
    assert_eq!(timeout_of(timeout, false), timeout);
}

#[test]
fn test_raw_foundry_agent_chat_client_init_timeout_none_leaves_client_unchanged() {
    assert_eq!(timeout_of(None, false), None);
}

#[test]
fn test_raw_foundry_agent_chat_client_init_applies_timeout_with_preview_enabled() {
    let timeout = Some(Duration::from_mins(2));
    assert_eq!(timeout_of(timeout, true), timeout);
}

#[test]
fn test_foundry_agent_chat_client_init() {
    let client = named(&Service::new()).agent_version("1.0");
    let client = client.build().unwrap();
    assert_eq!(client.agent_name(), "test-agent");
    assert_eq!(client.info().provider, "azure.ai.foundry");
}

#[test]
fn test_foundry_agent_chat_client_init_propagates_timeout() {
    let timeout = Some(Duration::from_secs(45));
    assert_eq!(timeout_of(timeout, false), timeout);
}

#[test]
fn test_foundry_agents_declare_hosted_agent_session_id_as_server_owned() {
    use agent_framework_core::Agent as _;
    let client = agent_client(&Service::new());
    assert_eq!(client.info().session_keys, KEYS);
    let agent = client.as_agent(|agent| agent).unwrap();
    assert_eq!(agent.session_keys(), KEYS);
    assert_eq!(agent.chat_agent().session_keys(), KEYS);
}

//! `FoundryAgentTests.cs`: where the requests of an agent go, and their headers.

use std::sync::{Arc, Mutex};

use agent_framework_core::AgentExt as _;
use agent_framework_core::types::ErrorKind;
use agent_framework_foundry::agent::AgentEndpoint;
use agent_framework_foundry::{FoundryAgent, FoundryProject};
use agent_framework_transport::{
    BoxFuture, Transport, TransportError, TransportRequest, TransportResponse,
};
use http::HeaderValue;

use crate::agents::{Script, answered, builder};
use crate::foundry::own;
use crate::requests::{Service, run};
use serde_json::json;

/// Below the address of the project.
const HOSTED: &str = "agents/it-happy-path/endpoint/protocols/openai/responses?api-version=v1";

/// An agent of a project that signs in itself.
fn agent(service: &Service, is_preview: bool) -> FoundryAgent {
    let client = builder().project(own(service).build().unwrap());
    let client = client.agent_name("it-happy-path").allow_preview(is_preview);
    client.build().unwrap().as_agent(|agent| agent).unwrap()
}

fn has_own_user_agent(is_preview: bool) {
    let service = Service::new();
    run(async { agent(&service, is_preview).run("Hello").await }).unwrap();
    let request = service.request();
    let user_agent = request.headers["user-agent"].to_str().unwrap();
    let own = format!("agent-framework-rust/{}", env!("CARGO_PKG_VERSION"));
    assert!(user_agent.starts_with(&own), "{user_agent}");
}

#[test]
fn run_async_sends_request_to_responses_api_async() {
    let service = Service::new();
    run(async { agent(&service, false).run("Hello").await }).unwrap();
    let request = service.request();
    assert_eq!(request.method, http::Method::POST);
    let path = "openai/v1/responses";
    assert_eq!(request.path, path);
}

#[test]
fn constructor_agent_framework_user_agent_header_added_to_requests_async() {
    has_own_user_agent(false);
}

#[test]
fn agent_endpoint_constructor_stamps_agent_framework_user_agent_segment_async() {
    has_own_user_agent(true);
}

#[test]
fn agent_endpoint_constructor_run_async_routes_through_per_agent_responses_url_async() {
    let service = Service::new();
    run(async { agent(&service, true).run("Hello").await }).unwrap();
    assert_eq!(service.request().path, HOSTED);
    let body = service.body();
    assert_eq!(body.get("agent_reference"), None);
    assert_eq!(body.get("model"), None);
}

#[test]
fn agent_endpoint_constructor_run_streaming_async_routes_through_per_agent_responses_url_async() {
    let service = Service::new();
    let answer = run(async { agent(&service, true).run("Hello").stream().finish().await });
    // The answer is no stream of events. Only the request counts here.
    drop(answer);
    assert_eq!(service.request().path, HOSTED);
    let body = service.body();
    assert_eq!(body["stream"], true);
    assert_eq!(body.get("agent_reference"), None);
    assert_eq!(body.get("model"), None);
}

/// Adds a header to each request, as a program can do it for its own reasons.
struct Tagged {
    service: Script,
    seen: Arc<Mutex<Vec<String>>>,
}

impl Transport for Tagged {
    fn send(
        &self,
        mut request: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
        self.seen.lock().unwrap().push(request.path.clone());
        let tag = HeaderValue::from_static("tag-1");
        request.headers.insert("x-test-tag", tag);
        self.service.send(request)
    }
}

#[test]
fn agent_endpoint_constructor_passes_through_caller_policy_on_per_agent_pipeline_async() {
    let service = Script::new([answered("a", json!({})), answered("b", json!({}))]);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let transport = Tagged {
        service: service.clone(),
        seen: Arc::clone(&seen),
    };
    let client = builder().project(FoundryProject::from_transport(transport));
    let client = client.agent_name("it-happy-path").allow_preview(true);
    let agent = client.build().unwrap().as_agent(|agent| agent).unwrap();
    run(async {
        agent.run("Hello").await.unwrap();
        agent.run("Hello").await.unwrap();
    });
    let requests = service.requests();
    assert_eq!(requests.len(), 2);
    for request in requests {
        assert_eq!(request.headers["x-test-tag"], "tag-1");
    }
    let seen = seen.lock().unwrap();
    assert!(seen.iter().all(|it| it == HOSTED), "{seen:?}");
}

/// The project and the name behind the address of an agent.
fn parts(address: &str) -> (String, String) {
    let parts = AgentEndpoint::parse(address).unwrap();
    (parts.project, parts.agent)
}

fn is_refused(address: &str) {
    let error = AgentEndpoint::parse(address).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    let text = error.message();
    assert!(text.contains("endpoint of the agent"), "{text}");
    assert!(!text.contains("h.example.com"), "{text}");
}

const PROJECT: &str = "https://h.example.com/api/projects/p1";

#[test]
fn parse_agent_endpoint_standard_shape_parses() {
    let found = parts(&format!("{PROJECT}/agents/a1/endpoint/protocols/openai"));
    assert_eq!(found, (PROJECT.to_owned(), "a1".to_owned()));
}

#[test]
fn parse_agent_endpoint_trailing_slash_parses() {
    let found = parts(&format!("{PROJECT}/agents/a1/endpoint/protocols/openai/"));
    assert_eq!(found, (PROJECT.to_owned(), "a1".to_owned()));
}

#[test]
fn parse_agent_endpoint_uppercase_agents_segment_parses() {
    let found = parts(&format!("{PROJECT}/Agents/a1/endpoint/protocols/OpenAI"));
    assert_eq!(found, (PROJECT.to_owned(), "a1".to_owned()));
}

#[test]
fn parse_agent_endpoint_special_chars_in_name_parses() {
    let address = format!("{PROJECT}/agents/it-happy_path-1/endpoint/protocols/openai");
    assert_eq!(parts(&address).1, "it-happy_path-1");
}

#[test]
fn parse_agent_endpoint_query_and_fragment_stripped() {
    let address = format!("{PROJECT}/agents/a/endpoint/protocols/openai?x=1#frag");
    assert_eq!(parts(&address), (PROJECT.to_owned(), "a".to_owned()));
}

#[test]
fn parse_agent_endpoint_sovereign_cloud_host_no_api_prefix_parses() {
    let project = "https://h.cognitive.microsoft.us/projects/p";
    let found = parts(&format!("{project}/agents/a1/endpoint/protocols/openai"));
    assert_eq!(found, (project.to_owned(), "a1".to_owned()));
}

#[test]
fn parse_agent_endpoint_missing_agents_segment_throws() {
    is_refused(&format!("{PROJECT}/openai/v1"));
    is_refused(&format!("{PROJECT}/anyseg/a1/endpoint/protocols/openai"));
}

#[test]
fn parse_agent_endpoint_wrong_suffix_throws() {
    is_refused(&format!("{PROJECT}/agents/a1/openai/v1"));
}

#[test]
fn parse_agent_endpoint_empty_agent_name_throws() {
    is_refused(&format!("{PROJECT}/agents//endpoint/protocols/openai"));
}

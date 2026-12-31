use std::time::Duration;

use agent_framework_core::telemetry::FreshProcess;
use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_core::{ChatClient as _, ChatOptions, Environment};
use agent_framework_foundry::{FoundryChatClient, FoundryChatClientBuilder};
use http::{HeaderMap, HeaderValue, StatusCode};
use serde_json::json;

use crate::foundry::{ENDPOINT, Tokens, client_of, given, own, send};
use crate::requests::{Service, hello, run};

fn header(service: &Service, name: &str) -> String {
    let request = service.request();
    let value = request.headers.get(name).expect("the header");
    value.to_str().unwrap().to_owned()
}

fn builder() -> FoundryChatClientBuilder {
    FoundryChatClient::builder().environment(Environment::empty())
}

fn refused(builder: FoundryChatClientBuilder) -> Error {
    let error = builder.build().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    error
}

#[test]
fn test_foundry_feature_usage_policy_refreshes_user_agent() {
    let _process = FreshProcess::start();
    for endpoint in [ENDPOINT, "https://project.openai.azure.com/openai/v1"] {
        let service = Service::new();
        let project = own(&service).endpoint(endpoint);
        let mut headers = HeaderMap::new();
        // The token of an old request goes away.
        let agent = HeaderValue::from_static("app/1.0 agent/1.0 (feat=v1.1)");
        headers.insert("user-agent", agent);
        let project = project.headers(headers).build().unwrap();
        let client = FoundryChatClient::builder().model("m").project(project);
        let client = client.build().unwrap();
        send(&client, hello(ChatOptions::default())).unwrap();
        assert_eq!(
            header(&service, "user-agent"),
            "app/1.0 agent/1.0 (feat=v1.1000000000000)"
        );
    }
}

/// Python follows the redirect and takes the token out for the second host. This client follows no redirect, so nothing at all goes to
/// the second host. A project at another host gets no token from the start.
#[test]
fn test_foundry_feature_usage_policy_removes_token_on_cross_origin_redirect() {
    let service = Service::with(StatusCode::FOUND, &json!({}));
    let project = own(&service).build().unwrap();
    let client = FoundryChatClient::builder().model("m").project(project);
    let client = client.build().unwrap();
    let error = send(&client, hello(ChatOptions::default())).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ChatClient);
    assert!(header(&service, "user-agent").contains("(feat=v1."));

    let service = Service::new();
    let project = own(&service).endpoint("https://example.com/redirected");
    let client = FoundryChatClient::builder().model("m");
    let client = client.project(project.build().unwrap()).build().unwrap();
    send(&client, hello(ChatOptions::default())).unwrap();
    assert!(!header(&service, "user-agent").contains("(feat=v1."));
}

#[test]
fn test_init() {
    let service = Service::new();
    let client = client_of(&service);
    assert_eq!(client.model(), "test-model");
    assert_eq!(client.info().model.as_deref(), Some("test-model"));
    assert_eq!(client.info().provider, "azure.ai.foundry");
    send(&client, hello(ChatOptions::default())).unwrap();
    // The project of the program gets the request without additions.
    let request = service.request();
    assert_eq!(request.path, "openai/v1/responses");
    for name in ["user-agent", "authorization"] {
        assert!(!request.headers.contains_key(name), "{name}");
    }
}

#[test]
fn test_init_applies_timeout_to_openai_client() {
    let service = Service::new();
    let timeout = Duration::from_millis(12_500);
    let client = builder().model("test-model").project(given(&service));
    let client = client.timeout(timeout).build().unwrap();
    send(&client, hello(ChatOptions::default())).unwrap();
    assert_eq!(service.request().call.idle_timeout, Some(timeout));
}

#[test]
fn test_init_without_timeout_keeps_openai_client() {
    let service = Service::new();
    send(&client_of(&service), hello(ChatOptions::default())).unwrap();
    assert_eq!(service.request().call.idle_timeout, None);
}

#[test]
fn test_init_with_default_header() {
    let service = Service::new();
    let mut headers = HeaderMap::new();
    headers.insert("x-unit-test", HeaderValue::from_static("test-guid"));
    let client = builder().model("test-model").project(given(&service));
    let client = client.headers(headers).build().unwrap();
    assert_eq!(client.model(), "test-model");
    send(&client, hello(ChatOptions::default())).unwrap();
    assert_eq!(header(&service, "x-unit-test"), "test-guid");
}

#[test]
fn test_init_with_project_endpoint_creates_project_client() {
    let _process = FreshProcess::start();
    let service = Service::new();
    let seen = service.clone();
    let client = builder()
        .project_endpoint(format!("{ENDPOINT}/"))
        .model("test-model")
        .credential(Tokens::default())
        .connect_with(move |address| {
            assert_eq!(address, ENDPOINT);
            Ok(seen.clone())
        })
        .build()
        .unwrap();
    assert_eq!(client.project().endpoint(), Some(ENDPOINT));
    assert_eq!(client.service_url(), format!("{ENDPOINT}/openai/v1/"));
    send(&client, hello(ChatOptions::default())).unwrap();
    assert_eq!(service.request().path, "openai/v1/responses");
    assert_eq!(header(&service, "authorization"), "Bearer secret-1");
    let version = env!("CARGO_PKG_VERSION");
    let agent = format!("agent-framework-rust/{version} (feat=v1.1000000000000)");
    assert_eq!(header(&service, "user-agent"), agent);
}

#[test]
fn test_init_with_empty_model_raises() {
    for builder in [builder(), builder().model("")] {
        let error = refused(builder.project(given(&Service::new())));
        assert!(error.message().contains("Model is required"), "{error}");
    }
    // The model comes first, also when all is missing.
    assert!(refused(builder()).message().contains("Model is required"));
}

#[test]
fn test_init_with_empty_project_source_raises() {
    let error = refused(builder().model("test-model"));
    let text = "Either 'project_endpoint' or 'project_client' is required";
    assert!(error.message().contains(text), "{error}");
    let error = refused(builder().model("test-model").project_endpoint(""));
    let text = "Azure AI project endpoint is required";
    assert!(error.message().contains(text), "{error}");
}

#[test]
fn test_init_with_project_endpoint_requires_credential() {
    let error = refused(builder().model("m").project_endpoint(ENDPOINT));
    let text = "Azure credential is required";
    assert!(error.message().contains(text), "{error}");
}

#[test]
fn test_configure_azure_monitor_resource_not_found() {
    let service = Service::with(StatusCode::OK, &json!({"value": []}));
    let client = client_of(&service);
    let found = run(client.project().application_insights()).unwrap();
    assert_eq!(found, None);
    let path = "connections?connectionType=AppInsights&api-version=v1";
    assert_eq!(service.request().path, path);
}

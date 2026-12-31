//! `FeatureUsageUserAgentPolicyTests.cs`: who gets the token with the used features.

use agent_framework_core::ChatOptions;
use agent_framework_core::telemetry::{FreshProcess, mark_feature_used};
use agent_framework_foundry::FoundryChatClient;
use http::{HeaderMap, HeaderValue, Method};

use crate::foundry::{own, send};
use crate::requests::{Service, hello, run};

/// The clients of one project at this address, with this `User-Agent`.
fn client(service: &Service, endpoint: &str, agent: &'static str) -> FoundryChatClient {
    let mut headers = HeaderMap::new();
    headers.insert("user-agent", HeaderValue::from_static(agent));
    let project = own(service).endpoint(endpoint).headers(headers);
    let client = FoundryChatClient::builder().model("m");
    client.project(project.build().unwrap()).build().unwrap()
}

/// The `User-Agent` of each request that arrived.
fn agents(service: &Service) -> Vec<String> {
    let requests = service.requests();
    let agents = requests.iter().map(|it| &it.headers["user-agent"]);
    agents.map(|it| it.to_str().unwrap().to_owned()).collect()
}

fn gets_token(endpoint: &str) -> bool {
    let service = Service::new();
    let client = client(&service, endpoint, "app/1.0");
    send(&client, hello(ChatOptions::default())).unwrap();
    agents(&service)[0].contains("(feat=")
}

#[test]
fn is_approved_origin_accepts_exact_and_dot_subdomain_https_foundry_origins() {
    for endpoint in [
        "https://services.ai.azure.com/",
        "https://project.services.ai.azure.com/api/projects/test",
        "https://SERVICES.AI.AZURE.COM./",
        "https://inference.ai.azure.com/",
        "https://model.inference.ai.azure.com/models",
        "https://openai.azure.com/",
    ] {
        assert!(gets_token(endpoint), "{endpoint}");
    }
}

#[test]
fn is_approved_origin_rejects_http_custom_lookalike_and_unrelated_origins() {
    // Here such a project does not exist, so no request can go there.
    let insecure = own(&Service::new()).endpoint("http://project.services.ai.azure.com/");
    insecure.build().unwrap_err();
    for endpoint in [
        "https://services.ai.azure.com.example.com/",
        "https://projectservices.ai.azure.com/",
        "https://evilservices.ai.azure.com/",
        "https://inference.ai.azure.com.evil.test/",
        "https://example.com/",
    ] {
        assert!(!gets_token(endpoint), "{endpoint}");
    }
}

#[test]
fn policy_refreshes_live_token_on_every_eligible_request_async() {
    let service = Service::new();
    let _process = FreshProcess::start();
    let endpoint = "https://project.services.ai.azure.com";
    let client = client(&service, endpoint, "app/1.0 (feat=v1.ff)");
    send(&client, hello(ChatOptions::default())).unwrap();
    mark_feature_used(0);
    send(&client, hello(ChatOptions::default())).unwrap();
    let expected = [
        "app/1.0 (feat=v1.1000000000000)",
        "app/1.0 (feat=v1.1000000000001)",
    ];
    assert_eq!(agents(&service), expected);
}

/// The names of the resources are no feature, so the token is empty here.
#[test]
fn policy_empty_token_preserves_base_header_byte_for_byte_async() {
    let _process = FreshProcess::start();
    let agent = "vendor/2.0  app/1.0 (custom=value)";
    let service = Service::with(http::StatusCode::OK, &serde_json::json!({"value": []}));
    let endpoint = "https://project.services.ai.azure.com";
    let client = client(&service, endpoint, agent);
    let found = run(client.project().application_insights()).unwrap();
    assert_eq!(found, None);
    assert_eq!(service.request().method, Method::GET);
    assert_eq!(agents(&service), [agent]);
}

#[test]
fn policy_ineligible_origin_removes_stale_comment_without_changing_base_header_async() {
    let service = Service::new();
    let endpoint = "https://project.services.ai.azure.com.evil.test";
    let agent = "vendor/2.0  app/1.0 (feat=v1.1)";
    let client = client(&service, endpoint, agent);
    send(&client, hello(ChatOptions::default())).unwrap();
    assert_eq!(agents(&service), ["vendor/2.0  app/1.0"]);
}

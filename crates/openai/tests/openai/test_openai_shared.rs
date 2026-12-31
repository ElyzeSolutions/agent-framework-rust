//! `packages/openai/tests/openai/test_openai_shared.py`.

use std::sync::Arc;

use agent_framework_core::telemetry::{FreshProcess, PRODUCT, mark_feature_used};
use agent_framework_openai::client::{
    AZURE_SCOPE, CredentialError, Environment, OpenAiChatClient, OpenAiChatClientBuilder,
    TokenCredential, token_from,
};
use agent_framework_openai::completions::OpenAiChatCompletionClient;
use agent_framework_openai::embeddings::OpenAiEmbeddingClient;
use agent_framework_transport::{BoxFuture, TransportRequest};
use http::{HeaderMap, HeaderName, HeaderValue};

use crate::requests::{Service, builder, hello, send};
use crate::test_openai_chat_client_azure::environment;

const ENDPOINT: &str = "https://test.openai.azure.com";

fn from(environment: Environment) -> OpenAiChatClientBuilder {
    OpenAiChatClient::builder()
        .environment(environment)
        .model("test-model")
}

fn ambient() -> Environment {
    Environment::empty()
        .with("OPENAI_API_KEY", "ambient-openai-key")
        .with("OPENAI_ORG_ID", "ambient-org")
        .with("OPENAI_PROJECT_ID", "ambient-project")
        .with("AZURE_OPENAI_API_KEY", "ambient-azure-key")
}

/// What arrives at the service, with all headers of the client.
fn sent(builder: OpenAiChatClientBuilder) -> (OpenAiChatClient, TransportRequest) {
    let service = Service::new();
    let seen = service.clone();
    let client = builder.connect_with(|_| Ok(service)).build().unwrap();
    let _ = send(&client, hello(<_>::default()));
    let request = seen.request();
    (client, request)
}

fn has(request: &TransportRequest, name: &str) -> bool {
    request.headers.contains_key(name)
}

fn is_azure(client: &OpenAiChatClient) -> bool {
    client.service().provider == "azure.ai.openai"
}

#[test]
fn test_service_settings_unwrap_api_key_at_sdk_boundary() {
    for azure in [false, true] {
        let mut builder = builder().model("test-model").api_key("test-secret-key");
        if azure {
            builder = builder.azure_endpoint(ENDPOINT);
        }
        let (client, request) = sent(builder);
        assert_eq!(is_azure(&client), azure);
        let (name, value) = if azure {
            ("api-key", "test-secret-key")
        } else {
            ("authorization", "Bearer test-secret-key")
        };
        assert_eq!(request.headers[name], value);
        // Only the request has the key. No text about the client or about the request shows it.
        let settings = serde_json::to_string(client.service()).unwrap();
        let headers = &request.headers;
        for text in [settings, format!("{client:?} {request:?} {headers:?}")] {
            assert!(!text.contains("test-secret-key"), "{text}");
        }
    }
}

#[test]
fn test_azure_route_suppresses_openai_metadata_environment() {
    for with_key in [true, false] {
        let builder = from(ambient())
            .azure_endpoint(ENDPOINT)
            .api_version("2024-12-01-preview");
        let builder = if with_key {
            builder.api_key("explicit-azure-key")
        } else {
            builder.credential(token_from(async || Ok("explicit-azure-token".to_owned())))
        };
        let (client, request) = sent(builder);
        assert!(is_azure(&client));
        if with_key {
            assert_eq!(request.headers["api-key"], "explicit-azure-key");
            assert!(!has(&request, "authorization"));
        } else {
            let value = &request.headers["authorization"];
            assert_eq!(value, "Bearer explicit-azure-token");
            assert!(!has(&request, "api-key"));
        }
        assert!(!has(&request, "openai-organization"));
        assert!(!has(&request, "openai-project"));
    }
}

#[test]
fn test_azure_openai_v1_bridge_suppresses_openai_metadata_environment() {
    let url = "https://test.openai.azure.com/openai/v1/";
    let credential = token_from(async || Ok("explicit-azure-token".to_owned()));
    let (client, request) = sent(from(ambient()).base_url(url).credential(credential));
    assert!(is_azure(&client));
    assert_eq!(client.service_url(), url);
    let value = &request.headers["authorization"];
    assert_eq!(value, "Bearer explicit-azure-token");
    for name in ["api-key", "openai-organization", "openai-project"] {
        assert!(!has(&request, name));
    }
}

fn headers(all: &[(&'static str, &'static str)]) -> HeaderMap {
    let header = |&(name, value)| {
        (
            HeaderName::from_static(name),
            HeaderValue::from_static(value),
        )
    };
    all.iter().map(header).collect()
}

#[test]
fn test_azure_route_preserves_explicit_metadata_headers() {
    let own = [
        ("authorization", "Bearer explicit-authorization"),
        ("openai-organization", "explicit-org"),
        ("openai-project", "explicit-project"),
        ("x-gateway-token", "explicit-gateway-token"),
    ];
    let builder = from(ambient())
        .api_key("explicit-azure-key")
        .azure_endpoint(ENDPOINT)
        .headers(headers(&own));
    let (client, request) = sent(builder);
    assert!(is_azure(&client));
    for (name, value) in own {
        assert_eq!(request.headers[name], value);
    }
}

#[test]
fn test_openai_route_retains_metadata_environment_fallback() {
    let builder = from(ambient()).api_key("explicit-openai-key");
    let (client, request) = sent(builder.base_url("https://example.test/v1/"));
    assert!(!is_azure(&client));
    assert_eq!(
        request.headers["authorization"],
        "Bearer explicit-openai-key"
    );
    assert_eq!(request.headers["openai-organization"], "ambient-org");
    assert_eq!(request.headers["openai-project"], "ambient-project");
}

/// A transport of the program knows its own headers. The client adds none about the organization.
#[test]
fn test_prebuilt_client_preserves_metadata_configuration() {
    let service = Service::new();
    let client = from(ambient()).transport(service.clone()).build().unwrap();
    assert!(!is_azure(&client));
    let _ = send(&client, hello(<_>::default()));
    let request = service.request();
    for name in ["authorization", "openai-organization", "openai-project"] {
        assert!(!has(&request, name));
    }
}

fn assert_version(builder: OpenAiChatClientBuilder, version: &str) {
    let builder = builder.api_key("test-key").azure_endpoint(ENDPOINT);
    let (client, request) = sent(builder);
    assert!(is_azure(&client));
    assert_eq!(client.service().api_version.as_deref(), Some(version));
    assert_eq!(request.path, format!("responses?api-version={version}"));
}

/// Without a version, the client asks for the newest one. Python gives its own default to this function.
#[test]
fn test_azure_api_version_precedence() {
    let own = || Environment::empty().with("AZURE_OPENAI_API_VERSION", "2025-04-01-preview");
    assert_version(from(Environment::empty()), "preview");
    assert_version(from(own()), "2025-04-01-preview");
    assert_version(from(own()).api_version("2024-10-21"), "2024-10-21");
}

#[test]
fn test_azure_api_version_from_env_file() {
    let file = std::env::temp_dir().join(format!("openai-{}.env", std::process::id()));
    std::fs::write(&file, "AZURE_OPENAI_API_VERSION=2025-04-01-preview\n").unwrap();
    assert_version(
        from(Environment::empty()).env_file(&file),
        "2025-04-01-preview",
    );
    std::fs::remove_file(file).unwrap();
}

#[test]
fn test_azure_clients_read_api_version_from_environment() {
    let environment = environment(&["AZURE_OPENAI_API_VERSION"]);
    let environment = environment.with("AZURE_OPENAI_API_VERSION", "2025-04-01-preview");
    let builder = OpenAiChatClient::builder().environment(environment.clone());
    let responses = builder.build().unwrap();
    let builder = OpenAiChatCompletionClient::builder().environment(environment.clone());
    let completions = builder.build().unwrap();
    let builder = OpenAiEmbeddingClient::builder().environment(environment);
    let embeddings = builder.build().unwrap();
    for service in [
        responses.service(),
        completions.service(),
        embeddings.service(),
    ] {
        let version = service.api_version.as_deref();
        assert_eq!(version, Some("2025-04-01-preview"));
    }
}

/// Gives the scope itself as the token.
struct Scope;

impl TokenCredential for Scope {
    fn token<'a>(&'a self, scope: &'a str) -> BoxFuture<'a, Result<String, CredentialError>> {
        Box::pin(async { Ok(scope.to_owned()) })
    }
}

fn token_of(credential: impl TokenCredential + 'static) -> HeaderValue {
    let builder = from(Environment::empty()).azure_endpoint(ENDPOINT);
    let (_, request) = sent(builder.credential(credential));
    request.headers["authorization"].clone()
}

#[test]
fn test_resolve_azure_async_credential_wraps_provider() {
    assert_eq!(token_of(Scope), format!("Bearer {AZURE_SCOPE}"));
}

/// A credential that knows its token now. In Rust it is the same trait.
#[test]
fn test_resolve_azure_sync_credential_wraps_provider() {
    assert_eq!(token_of(Arc::new(Scope)), format!("Bearer {AZURE_SCOPE}"));
}

/// A function knows its scope itself.
#[test]
fn test_resolve_azure_callable_token_provider_passthrough() {
    let token = token_of(token_from(async || Ok("own-token".to_owned())));
    assert_eq!(token, "Bearer own-token");
}

#[test]
fn test_ensure_async_token_provider_wraps_sync_provider() {
    let provider = || "sync-token".to_owned();
    let token = token_of(token_from(move || std::future::ready(Ok(provider()))));
    assert_eq!(token, "Bearer sync-token");
}

#[test]
fn test_ensure_async_token_provider_wraps_async_provider() {
    let token = token_of(token_from(async || {
        tokio::task::yield_now().await;
        Ok("async-token".to_owned())
    }));
    assert_eq!(token, "Bearer async-token");
}

#[test]
fn test_feature_usage_hook_stamps_approved_origin_and_strips_custom_origin() {
    let _process = FreshProcess::start();
    mark_feature_used(0);
    let agent = |endpoint: &str, own: &'static str| {
        let mut headers = HeaderMap::new();
        headers.insert("user-agent", HeaderValue::from_static(own));
        let builder = from(Environment::empty()).api_key("key").base_url(endpoint);
        let (_, request) = sent(builder.headers(headers));
        let agent = request.headers["user-agent"].to_str().unwrap();
        agent.to_owned()
    };
    let approved = agent("https://resource.openai.azure.com/openai/v1", "sdk/1.0");
    let token = "(feat=v1.100000000000001)";
    assert_eq!(approved, format!("{PRODUCT} sdk/1.0 {token}"));
    let gateway = "https://customer-gateway.example.com/v1";
    assert_eq!(
        agent(gateway, "sdk/1.0 (feat=v1.1)"),
        format!("{PRODUCT} sdk/1.0")
    );
}

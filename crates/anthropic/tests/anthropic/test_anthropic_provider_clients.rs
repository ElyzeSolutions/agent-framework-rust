//! The clients for Microsoft Foundry, Amazon Bedrock and Google Vertex AI.
//!
//! Python looks at the arguments for the package of the provider. This client has no such package, so the tests look at the request.

use std::io::Write as _;
use std::sync::{Arc, Mutex};

use agent_framework_anthropic::client::{
    AnthropicClient, AnthropicClientBuilder, Environment, Secret,
};
use agent_framework_core::ChatOptions;
use agent_framework_core::types::ErrorKind;
use agent_framework_testkit::Logs;
use agent_framework_transport::{
    BoxFuture, Transport, TransportError, TransportRequest, TransportResponse,
};

use crate::requests::{Service, hello, send, whole};

fn file(lines: &str) -> tempfile::NamedTempFile {
    let mut file = tempfile::NamedTempFile::new().unwrap();
    file.write_all(lines.as_bytes()).unwrap();
    file
}

/// Sends one request and gives the address of the service and the request.
macro_rules! sent {
    ($builder:expr) => {{
        let service = Service::new();
        let own = service.clone();
        let address = Arc::new(Mutex::new(String::new()));
        let seen = Arc::clone(&address);
        let client = $builder
            .connect_with(move |address| {
                address.clone_into(&mut seen.lock().unwrap());
                Ok(own)
            })
            .build()
            .unwrap();
        send(&client, whole(hello(ChatOptions::default()))).unwrap();
        let address = address.lock().unwrap().clone();
        (client, address, service.request())
    }};
}

fn header(request: &TransportRequest, name: &str) -> String {
    let value = request.headers.get(name);
    value.map_or_default(|value| value.to_str().unwrap().to_owned())
}

const FOUNDRY: &str = "https://test-resource.services.ai.azure.com/anthropic/";

fn check_foundry(sent: &(AnthropicClient, String, TransportRequest)) {
    let (client, address, request) = sent;
    assert_eq!(client.model(), Some("claude-foundry-test"));
    assert_eq!(address, FOUNDRY);
    assert_eq!(client.service_url(), FOUNDRY);
    assert_eq!(request.path, "v1/messages?beta=true");
    assert_eq!(header(request, "api-key"), "test-key");
    assert!(header(request, "user-agent").starts_with("agent-framework-rust/"));
}

#[test]
fn test_raw_anthropic_foundry_client_creates_sdk_client_from_settings() {
    let file = file(
        "ANTHROPIC_CHAT_MODEL=claude-foundry-test\nANTHROPIC_FOUNDRY_API_KEY=test-key\n\
         ANTHROPIC_FOUNDRY_RESOURCE=test-resource\n",
    );
    for key in [None, Some(Secret::from("test-key"))] {
        let builder = AnthropicClient::foundry().environment(Environment::empty());
        let builder = builder.env_file(file.path());
        let builder = match key {
            Some(key) => builder.api_key(key),
            None => builder,
        };
        check_foundry(&sent!(builder));
    }
}

#[test]
fn test_raw_anthropic_foundry_client_creates_sdk_client_from_base_url_settings() {
    let file = file(&format!(
        "ANTHROPIC_CHAT_MODEL=claude-foundry-test\nANTHROPIC_FOUNDRY_API_KEY=test-key\n\
         ANTHROPIC_FOUNDRY_BASE_URL={FOUNDRY}\n",
    ));
    let builder = AnthropicClient::foundry().environment(Environment::empty());
    check_foundry(&sent!(builder.env_file(file.path())));
}

#[test]
fn test_raw_anthropic_foundry_client_requires_resource_or_base_url() {
    let builder = AnthropicClient::foundry().environment(Environment::empty());
    let error = builder.build().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::SettingNotFound);
    let expected = "Anthropic Foundry requires either `resource`/`ANTHROPIC_FOUNDRY_RESOURCE` \
                    or `base_url`/`ANTHROPIC_FOUNDRY_BASE_URL`.";
    assert!(error.to_string().contains(expected), "{error}");
}

fn bedrock() -> AnthropicClientBuilder<agent_framework_anthropic::client::Bedrock> {
    let builder = AnthropicClient::bedrock().environment(Environment::empty());
    let builder = builder.model("claude-bedrock-test");
    builder
        .aws_access_key("access-key")
        .aws_secret_key("secret-key")
}

#[test]
fn test_raw_anthropic_bedrock_client_creates_sdk_client_from_arguments() {
    let builder = bedrock()
        .aws_session_token("session-token")
        .aws_region("us-east-1");
    let (client, address, request) = sent!(builder);
    assert_eq!(client.model(), Some("claude-bedrock-test"));
    assert_eq!(address, "https://bedrock-runtime.us-east-1.amazonaws.com/");
    assert_eq!(request.path, "model/claude-bedrock-test/invoke");
    assert_eq!(header(&request, "x-amz-security-token"), "session-token");
    let signature = header(&request, "authorization");
    assert!(
        signature.starts_with("AWS4-HMAC-SHA256 Credential=access-key/"),
        "{signature}"
    );
    assert!(signature.contains("/us-east-1/bedrock/aws4_request"));
    assert!(!format!("{client:?}{request:?}").contains("secret-key"));
}

#[test]
fn test_raw_anthropic_bedrock_client_preserves_default_region() {
    let logs = Logs::start();
    let (_, address, _) = sent!(bedrock());
    assert_eq!(address, "https://bedrock-runtime.us-east-1.amazonaws.com/");
    let warnings = logs.warnings();
    let expected = "No AWS region specified, defaulting to us-east-1";
    assert!(
        warnings.iter().any(|line| line.contains(expected)),
        "{warnings:?}"
    );
}

#[test]
fn test_raw_anthropic_bedrock_client_uses_profile_region() {
    let config =
        file("[default]\nregion = us-west-2\n[profile test-profile]\nregion = eu-west-1\n");
    let path = config.path().to_str().unwrap();
    let environment = Environment::empty().with("AWS_CONFIG_FILE", path);
    let builder = bedrock()
        .environment(environment)
        .aws_profile("test-profile");
    let (_, address, _) = sent!(builder);
    assert_eq!(address, "https://bedrock-runtime.eu-west-1.amazonaws.com/");
}

#[test]
fn test_raw_anthropic_vertex_client_creates_sdk_client_from_arguments() {
    let builder = AnthropicClient::vertex().environment(Environment::empty());
    let builder = builder.model("claude-vertex-test").region("us-central1");
    let (client, address, request) = sent!(
        builder
            .project_id("test-project")
            .access_token("access-token")
    );
    assert_eq!(client.model(), Some("claude-vertex-test"));
    assert_eq!(address, "https://us-central1-aiplatform.googleapis.com/v1/");
    let path = "projects/test-project/locations/us-central1/publishers/anthropic/models/claude-vertex-test:rawPredict";
    assert_eq!(request.path, path);
    assert_eq!(header(&request, "authorization"), "Bearer access-token");
}

/// Tells the test when it is dropped.
struct Held(#[expect(dead_code, reason = "only its count matters")] Arc<()>);

impl Transport for Held {
    fn send(
        &self,
        _: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
        unreachable!("no request")
    }
}

/// Python closes only a connection that the client made. In Rust each connection ends with its last owner: the client owns the one
/// that it made, and the program keeps its own one with an `Arc`.
#[test]
fn test_anthropic_client_context_ownership() {
    let made = Arc::new(());
    let own = Held(Arc::clone(&made));
    let client = bedrock().connect_with(move |_| Ok(own)).build().unwrap();
    let other = client.clone();
    drop(client);
    assert_eq!(Arc::strong_count(&made), 2);
    drop(other);
    assert_eq!(Arc::strong_count(&made), 1);

    let kept: Arc<dyn Transport> = Arc::new(Held(Arc::clone(&made)));
    let client = bedrock().transport(Arc::clone(&kept)).build().unwrap();
    drop(client);
    assert_eq!((Arc::strong_count(&kept), Arc::strong_count(&made)), (1, 2));
}

//! `packages/openai/tests/openai/test_openai_chat_client_azure.py`. The tests of Python that call the real service are not here.

use std::sync::{Arc, Mutex};

use agent_framework_core::ChatClient;
use agent_framework_core::types::ErrorKind;
use agent_framework_openai::client::{
    CredentialError, Environment, OpenAiChatClient, OpenAiChatClientBuilder, TokenCredential,
    token_from,
};
use agent_framework_transport::BoxFuture;

use crate::requests::{Service, hello, send};

pub(crate) const ENDPOINT: &str = "https://test-endpoint.openai.azure.com";

/// The variables of Azure. A test leaves some of them out or adds others.
pub(crate) fn environment(without: &[&str]) -> Environment {
    let all = [
        ("AZURE_OPENAI_ENDPOINT", ENDPOINT),
        ("AZURE_OPENAI_CHAT_MODEL", "test_responses_deployment"),
        ("AZURE_OPENAI_CHAT_COMPLETION_MODEL", "test_chat_deployment"),
        ("AZURE_OPENAI_EMBEDDING_MODEL", "test_embedding_deployment"),
        ("AZURE_OPENAI_MODEL", "test_deployment"),
        ("AZURE_OPENAI_API_KEY", "test_api_key"),
        ("AZURE_OPENAI_API_VERSION", "2024-12-01-preview"),
    ];
    let kept = all.into_iter().filter(|(name, _)| !without.contains(name));
    kept.fold(Environment::empty(), |all, (name, value)| {
        all.with(name, value)
    })
}

pub(crate) fn with_openai(environment: Environment) -> Environment {
    environment
        .with("OPENAI_API_KEY", "test-dummy-key")
        .with("OPENAI_MODEL", "gpt-5")
}

fn builder(environment: Environment) -> OpenAiChatClientBuilder {
    OpenAiChatClient::builder().environment(environment)
}

fn is_azure(client: &OpenAiChatClient) -> bool {
    client.info().provider == "azure.ai.openai"
}

#[test]
fn test_init_with_azure_endpoint() {
    let credential = token_from(async || Ok("token".to_owned()));
    let client = builder(environment(&[]))
        .credential(credential)
        .build()
        .unwrap();
    assert_eq!(client.model(), Some("test_responses_deployment"));
    assert!(is_azure(&client));
    assert_eq!(client.service().azure_endpoint.as_deref(), Some(ENDPOINT));
}

#[test]
fn test_init_auto_detects_azure_env() {
    let client = builder(environment(&[])).build().unwrap();
    assert_eq!(client.model(), Some("test_responses_deployment"));
    assert!(is_azure(&client));
    assert_eq!(client.service().azure_endpoint.as_deref(), Some(ENDPOINT));
}

#[test]
fn test_openai_api_key_wins_over_azure_env() {
    let client = builder(with_openai(environment(&[]))).build().unwrap();
    assert_eq!(client.model(), Some("gpt-5"));
    assert!(!is_azure(&client));
    assert_eq!(client.service().azure_endpoint, None);
}

#[test]
fn test_api_version_alone_does_not_override_openai_api_key() {
    let builder = builder(with_openai(environment(&[]))).api_version("2024-10-21");
    let client = builder.build().unwrap();
    assert_eq!(client.model(), Some("gpt-5"));
    assert!(!is_azure(&client));
    assert_eq!(client.service().azure_endpoint, None);
}

#[test]
fn test_explicit_credential_wins_over_openai_api_key() {
    let service = Service::new();
    let seen = service.clone();
    let client = builder(with_openai(environment(&[])))
        .credential(token_from(async || Ok("token".to_owned())))
        .connect_with(|_| Ok(service))
        .build()
        .unwrap();
    assert_eq!(client.model(), Some("test_responses_deployment"));
    assert!(is_azure(&client));
    assert_eq!(client.service().azure_endpoint.as_deref(), Some(ENDPOINT));
    let _ = send(&client, hello(<_>::default()));
    let sent = seen.request();
    assert_eq!(sent.headers["authorization"], "Bearer token");
    assert!(!sent.headers.contains_key("api-key"));
}

#[test]
fn test_init_falls_back_to_generic_azure_deployment_env() {
    let client = builder(environment(&["AZURE_OPENAI_CHAT_MODEL"]))
        .build()
        .unwrap();
    assert_eq!(client.model(), Some("test_deployment"));
    assert!(is_azure(&client));
}

fn assert_has_no_model(environment: Environment) {
    let error = builder(environment).build().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::SettingNotFound);
    assert!(
        error
            .message()
            .contains("Azure OpenAI client requires a model")
    );
}

#[test]
fn test_init_does_not_fall_back_to_openai_responses_model_for_azure_env() {
    let environment = environment(&["AZURE_OPENAI_CHAT_MODEL", "AZURE_OPENAI_MODEL"]);
    assert_has_no_model(environment.with("OPENAI_CHAT_MODEL", "test_responses_model"));
}

#[test]
fn test_init_does_not_fall_back_to_openai_model_for_azure_env() {
    let environment = environment(&["AZURE_OPENAI_CHAT_MODEL", "AZURE_OPENAI_MODEL"]);
    assert_has_no_model(environment.with("OPENAI_MODEL", "gpt-5"));
}

/// Writes down for which scope the client wants a token.
pub(crate) struct Asked(pub(crate) Arc<Mutex<Vec<String>>>);

impl TokenCredential for Asked {
    fn token<'a>(&'a self, scope: &'a str) -> BoxFuture<'a, Result<String, CredentialError>> {
        self.0.lock().unwrap().push(scope.to_owned());
        Box::pin(async { Ok("token".to_owned()) })
    }
}

/// The client asks the credential itself, once for each request.
#[test]
fn test_init_with_credential_wraps_async_token_credential() {
    let scopes = Arc::default();
    let client = builder(with_openai(environment(&[])))
        .credential(Asked(Arc::clone(&scopes)))
        .connect_with(|_| Ok(Service::new()))
        .build()
        .unwrap();
    assert!(is_azure(&client));
    assert!(scopes.lock().unwrap().is_empty());
    let _ = send(&client, hello(<_>::default()));
    let _ = send(&client, hello(<_>::default()));
    let scope = "https://cognitiveservices.azure.com/.default";
    assert_eq!(*scopes.lock().unwrap(), [scope, scope]);
}

#[test]
fn test_init_uses_default_azure_api_version() {
    let credential = token_from(async || Ok("token".to_owned()));
    let builder = builder(environment(&["AZURE_OPENAI_API_VERSION"]));
    let client = builder.credential(credential).build().unwrap();
    assert_eq!(client.model(), Some("test_responses_deployment"));
    assert_eq!(client.service().api_version.as_deref(), Some("preview"));
}

#[test]
fn test_openai_base_url_wins_over_azure_aliases() {
    let url = "https://custom-openai-endpoint.com/v1";
    let environment = with_openai(environment(&[])).with("OPENAI_BASE_URL", url);
    let client = builder(environment).build().unwrap();
    assert_eq!(client.model(), Some("gpt-5"));
    assert!(!is_azure(&client));
    assert_eq!(client.service().azure_endpoint, None);
    assert_eq!(
        client.service_url(),
        "https://custom-openai-endpoint.com/v1/"
    );
}

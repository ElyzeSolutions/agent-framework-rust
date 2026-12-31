//! The credential on the wire.

use agent_framework_azure_ai_search::{AzureSearchContext, AzureSearchSettings, SearchConnection};
use agent_framework_core::{Environment, Secret, Settings};
use agent_framework_types::{ErrorKind, Message, Result};

use crate::support::Person;
use crate::support::context::run_with;
use crate::support::wire::one_answer;

/// The first request of a provider that connects in this way.
async fn request(connect: impl FnOnce(&AzureSearchSettings) -> Result<SearchConnection>) -> String {
    let (address, request) = one_answer("{}").await;
    let variables = Environment::empty()
        .with("AZURE_SEARCH_ENDPOINT", address)
        .with("AZURE_SEARCH_API_KEY", "env-key");
    let settings = Settings::new("AZURE_SEARCH_").with_environment(variables);
    let settings = AzureSearchSettings::new().or_from(&settings).unwrap();
    let provider = AzureSearchContext::builder(connect(&settings).unwrap()).index_name("idx");
    // The server answers only the first request, so the search itself fails.
    let input = vec![Message::user("question")];
    drop(run_with(&provider.build().unwrap(), input).await);
    request.await.unwrap()
}

#[tokio::test]
async fn test_api_key_unwrapped() {
    for key in [Secret::from("test-key"), "test-key".into()] {
        let request =
            request(|settings| SearchConnection::with_key(&settings.clone().api_key(key)));
        let request = request.await;
        assert!(request.contains("\r\napi-key: test-key\r\n"), "{request}");
    }
}

#[tokio::test]
async fn test_token_credential_used() {
    let person = Person::new("a-token");
    let request = request(|settings| SearchConnection::with_token(settings, person)).await;
    assert!(request.contains("\r\nauthorization: bearer a-token\r\n"));
    assert!(!request.contains("env-key"), "{request}");
}

#[test]
fn test_no_credential_raises() {
    let settings = AzureSearchSettings::new().endpoint("https://test.search.windows.net");
    let error = SearchConnection::with_key(&settings).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::SettingNotFound);
    assert!(error.to_string().contains("API key or a token"), "{error}");
}

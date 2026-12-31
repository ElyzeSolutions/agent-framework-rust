//! The settings of a provider that searches an index.

use agent_framework_azure_ai_search::{AzureSearchContext, AzureSearchSettings, SearchConnection};
use agent_framework_core::{ContextProvider, Environment, Secret, Settings};
use agent_framework_types::{ErrorKind, Message};
use agent_framework_vectors::testing::FakeService;
use serde_json::json;

use crate::support::context::{
    ID, PROMPT, connection, documents, from_index, knowledge_service, run_with, search_body,
    semantic,
};

#[test]
fn test_valid_init() {
    let service = FakeService::unused();
    let provider = semantic(&service).build().unwrap();
    assert_eq!(provider.id(), ID);
    assert_eq!(provider.index_name(), "test-index");
    assert!(service.seen().is_empty());
}

#[test]
fn test_source_id_set() {
    let provider = semantic(&FakeService::unused()).id("my-source");
    assert_eq!(provider.build().unwrap().id(), "my-source");
}

#[test]
fn test_missing_endpoint_raises() {
    let settings = AzureSearchSettings::new().index_name("idx").api_key("key");
    let error = SearchConnection::with_key(&settings).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::SettingNotFound);
    assert!(error.to_string().contains("endpoint"), "{error}");
}

#[test]
fn test_missing_index_name_semantic_raises() {
    let connection = SearchConnection::over(FakeService::unused());
    let error = AzureSearchContext::builder(connection).build().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::SettingNotFound);
    assert!(error.to_string().contains("index_name"), "{error}");
}

#[test]
fn test_env_variable_fallback() {
    let variables = Environment::empty()
        .with("AZURE_SEARCH_ENDPOINT", "https://env.search.windows.net")
        .with("AZURE_SEARCH_INDEX_NAME", "env-index")
        .with("AZURE_SEARCH_API_KEY", "env-key");
    let settings = Settings::new("AZURE_SEARCH_").with_environment(variables);
    let settings = AzureSearchSettings::new().or_from(&settings).unwrap();
    assert_eq!(
        settings.endpoint.as_deref(),
        Some("https://env.search.windows.net")
    );
    assert_eq!(
        settings.api_key.as_ref().map(Secret::expose),
        Some("env-key")
    );
    let connection = SearchConnection::with_key(&settings).unwrap();
    let provider = AzureSearchContext::builder(connection).settings(settings);
    assert_eq!(provider.build().unwrap().index_name(), "env-index");
}

#[tokio::test]
async fn test_top_k_and_semantic_config() {
    let service = documents(Vec::new());
    let provider = semantic(&service)
        .top(10)
        .semantic_configuration("my-config")
        .build()
        .unwrap();
    let input = vec![Message::user("question")];
    assert_eq!(run_with(&provider, input).await.unwrap().len(), 0);
    let body = search_body(&service);
    assert_eq!(body["top"], 10);
    assert_eq!(body["semanticConfiguration"], "my-config");
}

async fn first_message(prompt: Option<&str>) -> String {
    let service = documents(vec![json!({ "id": "1", "content": "text" })]);
    let mut provider = semantic(&service);
    if let Some(prompt) = prompt {
        provider = provider.prompt(prompt);
    }
    let input = vec![Message::user("question")];
    let found = run_with(&provider.build().unwrap(), input).await.unwrap();
    found[0].text()
}

#[tokio::test]
async fn test_default_context_prompt() {
    assert_eq!(first_message(None).await, PROMPT);
}

#[tokio::test]
async fn test_custom_context_prompt() {
    assert_eq!(
        first_message(Some("Custom prompt:")).await,
        "Custom prompt:"
    );
}

/// The model of a new knowledge base is the one that the program named.
async fn deployment(name: &str) {
    use agent_framework_azure_ai_search::KnowledgeModel;
    let service = knowledge_service(&[], json!({}));
    let model = KnowledgeModel::new("https://aoai.openai.azure.com", name);
    let provider = from_index(connection(&service, "2026-04-01")).model(model);
    let input = vec![Message::user("question")];
    run_with(&provider.build().unwrap(), input).await.unwrap();
    let made = service.find("PUT", "knowledgebases('test-index-kb')");
    let parameters = &made[0].body["models"][0]["azureOpenAIParameters"];
    assert_eq!(parameters["deploymentId"], name);
    assert_eq!(parameters["modelName"], name);
}

#[tokio::test]
async fn test_model_is_stored() {
    deployment("my-deploy").await;
}

#[tokio::test]
async fn test_model_explicit() {
    deployment("gpt-4").await;
}

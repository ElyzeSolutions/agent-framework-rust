//! Which knowledge base a provider uses, and what it needs.

use agent_framework_azure_ai_search::{
    AzureSearchSettings, KnowledgeBaseContext, KnowledgeBaseContextBuilder, KnowledgeModel,
    KnowledgeSource, SearchConnection,
};
use agent_framework_types::{Error, ErrorKind, Message};
use agent_framework_vectors::testing::{FakeService, Seen};
use serde_json::json;

use crate::support::context::{agentic, from_index, knowledge_service, model, run_with, semantic};

fn builder() -> KnowledgeBaseContextBuilder {
    KnowledgeBaseContext::builder(SearchConnection::over(FakeService::unused()))
}

fn refused(builder: KnowledgeBaseContextBuilder, kind: ErrorKind, word: &str) -> Error {
    let error = builder.build().unwrap_err();
    assert_eq!(error.kind(), kind);
    assert!(error.to_string().contains(word), "{error}");
    error
}

#[test]
fn test_both_index_and_kb_raises() {
    let both = || {
        builder()
            .index_name("idx")
            .knowledge_base_name("kb")
            .model(model())
    };
    refused(both(), ErrorKind::SettingNotFound, "multiple were set");
    let settings = AzureSearchSettings::new()
        .index_name("idx")
        .knowledge_base_name("kb");
    let settings = builder().settings(settings).model(model());
    refused(settings, ErrorKind::SettingNotFound, "multiple were set");
}

#[test]
fn test_neither_index_nor_kb_raises() {
    refused(builder(), ErrorKind::SettingNotFound, "none was set");
}

#[test]
fn test_missing_model_raises() {
    refused(
        builder().index_name("idx"),
        ErrorKind::InvalidValue,
        "model",
    );
    let model = KnowledgeModel::new("https://aoai.openai.azure.com", " ");
    let blank = builder().index_name("idx").model(model);
    refused(blank, ErrorKind::InvalidValue, "deployment");
}

#[test]
fn test_vector_field_without_embedding_raises() {
    let provider = semantic(&FakeService::unused()).vector_field("embedding");
    let error = provider.build().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.to_string().contains("embedder"), "{error}");
}

#[test]
fn test_duplicate_knowledge_source_params_raises() {
    let source = || KnowledgeSource::new("src", "searchIndex");
    let twice = builder()
        .knowledge_base_name("kb")
        .source(source())
        .source(source());
    refused(twice, ErrorKind::InvalidValue, "'src' is there two times");
}

#[test]
fn test_agentic_missing_aoai_url_with_index_raises() {
    let model = KnowledgeModel::new("", "deploy");
    let provider = builder().index_name("idx").model(model);
    refused(provider, ErrorKind::InvalidValue, "resource_url");
}

#[tokio::test]
async fn test_agentic_with_kb_name_sets_use_existing() {
    let service = knowledge_service(&[], json!({}));
    let provider = agentic(&service)
        .knowledge_base_name("my-kb")
        .build()
        .unwrap();
    assert_eq!(provider.knowledge_base_name(), "my-kb");
    run_with(&provider, vec![Message::user("question")])
        .await
        .unwrap();
    let lines: Vec<_> = service.seen().iter().map(Seen::line).collect();
    assert_eq!(
        lines,
        [
            "GET knowledgebases('my-kb')",
            "POST knowledgebases('my-kb')/retrieve"
        ]
    );
}

#[tokio::test]
async fn test_agentic_with_index_generates_kb_name() {
    let service = knowledge_service(&[], json!({}));
    let provider = from_index(SearchConnection::over(service.clone()))
        .build()
        .unwrap();
    assert_eq!(provider.knowledge_base_name(), "test-index-kb");
    run_with(&provider, vec![Message::user("question")])
        .await
        .unwrap();
    assert_eq!(
        service.find("PUT", "knowledgebases('test-index-kb')").len(),
        1
    );
}

#[test]
fn test_agentic_explicit_kb_ignores_env_index_name() {
    let settings = AzureSearchSettings::new().index_name("env-index");
    let provider = builder().knowledge_base_name("my-kb").settings(settings);
    assert_eq!(provider.build().unwrap().knowledge_base_name(), "my-kb");
}

#[test]
fn test_agentic_explicit_index_ignores_env_kb_name() {
    let settings = AzureSearchSettings::new().knowledge_base_name("env-kb");
    let provider = builder()
        .index_name("idx")
        .model(model())
        .settings(settings);
    assert_eq!(provider.build().unwrap().knowledge_base_name(), "idx-kb");
}

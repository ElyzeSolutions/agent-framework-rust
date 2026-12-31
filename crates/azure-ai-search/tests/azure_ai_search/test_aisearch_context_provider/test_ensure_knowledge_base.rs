//! The knowledge base is ready before the first question.

use agent_framework_azure_ai_search::{
    KnowledgeBaseContext, KnowledgeOutput, RetrievalEffort, SearchConnection,
};
use agent_framework_core::Secret;
use agent_framework_types::ErrorKind;
use agent_framework_vectors::testing::{FakeService, Seen};
use serde_json::{Value, json};

use crate::support::context::{
    AGENTIC, agentic, ask, connection, from_index, knowledge_service, model,
};

const SOURCE: &str = "test-index-source";

fn lines(service: &FakeService) -> Vec<String> {
    service.seen().iter().map(Seen::line).collect()
}

/// The definition of the knowledge base that the provider made.
fn made(service: &FakeService) -> Value {
    let made = service.find("PUT", "knowledgebases('test-index-kb')");
    assert_eq!(made.len(), 1);
    // The service refuses a PUT without it.
    assert_eq!(made[0].header("prefer"), "return=representation");
    made[0].body.clone()
}

#[tokio::test]
async fn test_already_initialized_returns_early() {
    let service = knowledge_service(&[("web-source", "web")], json!({}));
    let provider = agentic(&service).build().unwrap();
    ask(&provider, "one").await;
    service.forget();
    ask(&provider, "two").await;
    assert_eq!(lines(&service), ["POST knowledgebases('kb')/retrieve"]);
}

#[test]
fn test_missing_kb_name_raises() {
    let provider = agentic(&FakeService::unused()).knowledge_base_name("");
    let error = provider.build().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.to_string().contains("knowledge_base_name"), "{error}");
}

#[tokio::test]
async fn test_existing_kb_sets_initialized() {
    let service = knowledge_service(&[], json!({}));
    let provider = agentic(&service).build().unwrap();
    for _ in 0..2 {
        ask(&provider, "question").await;
    }
    assert_eq!(service.find("GET", "knowledgebases('kb')").len(), 1);
    assert_eq!(service.find("PUT", "").len(), 0);
}

#[test]
fn test_missing_index_name_raises() {
    let connection = SearchConnection::over(FakeService::unused());
    let provider = KnowledgeBaseContext::builder(connection)
        .index_name("")
        .model(model());
    let error = provider.build().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.to_string().contains("index_name"), "{error}");
}

#[tokio::test]
async fn test_creates_knowledge_source_when_not_found() {
    for key in [None, Some(Secret::from("aoai-key"))] {
        let service = knowledge_service(&[], json!({}));
        let mut model = model();
        if let Some(key) = key.clone() {
            model = model.api_key(key);
        }
        assert!(!format!("{model:?}").contains("aoai-key"));
        let provider = from_index(SearchConnection::over(service.clone())).model(model);
        ask(&provider.build().unwrap(), "question").await;
        let source = service.find("POST", "knowledgesources");
        assert_eq!(source.len(), 1);
        let expected = json!({
            "name": SOURCE,
            "description": "Knowledge source for test-index search index",
            "kind": "searchIndex",
            "searchIndexParameters": { "searchIndexName": "test-index" },
        });
        assert_eq!(source[0].body, expected);
        let mut parameters = json!({
            "resourceUri": "https://aoai.openai.azure.com",
            "deploymentId": "gpt-4",
            "modelName": "gpt-4",
        });
        if let Some(key) = &key {
            parameters["apiKey"] = json!(key.expose());
        }
        let expected = json!({
            "name": "test-index-kb",
            "description": "Knowledge Base for multi-hop retrieval across test-index",
            "knowledgeSources": [{ "name": SOURCE }],
            "models": [{ "kind": "azureOpenAI", "azureOpenAIParameters": parameters }],
        });
        assert_eq!(made(&service), expected);
    }
}

#[tokio::test]
async fn test_uses_existing_knowledge_source() {
    let service = knowledge_service(&[(SOURCE, "searchIndex")], json!({}));
    let provider = from_index(SearchConnection::over(service.clone()));
    ask(&provider.build().unwrap(), "question").await;
    assert_eq!(service.find("POST", "knowledgesources").len(), 0);
    made(&service);
}

#[tokio::test]
async fn test_answer_synthesis_output_mode() {
    let service = knowledge_service(&[], json!({}));
    let provider = from_index(connection(&service, AGENTIC));
    let provider = provider.output(KnowledgeOutput::AnswerSynthesis).build();
    ask(&provider.unwrap(), "question").await;
    assert_eq!(made(&service)["outputMode"], "answerSynthesis");
}

#[tokio::test]
async fn test_medium_reasoning_effort() {
    let service = knowledge_service(&[], json!({}));
    let provider = from_index(connection(&service, AGENTIC));
    let provider = provider.effort(RetrievalEffort::Medium).build();
    ask(&provider.unwrap(), "question").await;
    let made = made(&service);
    assert_eq!(
        made["retrievalReasoningEffort"],
        json!({ "kind": "medium" })
    );
    assert_eq!(made["outputMode"], "extractiveData");
}

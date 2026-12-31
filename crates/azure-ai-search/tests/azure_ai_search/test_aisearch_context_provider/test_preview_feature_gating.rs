//! What only a preview version of the interface can do.

use agent_framework_azure_ai_search::{
    KnowledgeBaseContextBuilder, KnowledgeOutput, RetrievalEffort,
};
use agent_framework_types::{ErrorKind, Message};
use agent_framework_vectors::testing::FakeService;
use serde_json::{Value, json};

use crate::support::context::{
    AGENTIC, agentic, agentic_preview, connection, from_index, knowledge_service, retrieve_body,
    run_with,
};

fn refused(builder: KnowledgeBaseContextBuilder, word: &str) {
    let error = builder.build().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Unsupported);
    assert!(error.to_string().contains(word), "{error}");
}

#[test]
fn test_answer_synthesis_rejected_without_preview_sdk() {
    let provider = agentic(&FakeService::unused()).output(KnowledgeOutput::AnswerSynthesis);
    refused(provider, "answer_synthesis");
}

#[test]
fn test_medium_effort_rejected_without_preview_sdk() {
    let provider = agentic(&FakeService::unused()).effort(RetrievalEffort::Medium);
    refused(provider, "reasoning_effort");
}

#[test]
fn test_low_effort_rejected_without_preview_sdk() {
    let provider = agentic(&FakeService::unused()).effort(RetrievalEffort::Low);
    refused(provider, "reasoning_effort");
}

async fn asked(service: &FakeService, provider: KnowledgeBaseContextBuilder) -> Value {
    let provider = provider.build().unwrap();
    run_with(&provider, vec![Message::user("question")])
        .await
        .unwrap();
    retrieve_body(service)
}

/// A stable version does not know the fields, also not with their defaults.
#[tokio::test]
async fn test_defaults_allowed_without_preview_sdk() {
    let service = knowledge_service(&[], json!({}));
    let body = asked(&service, agentic(&service)).await;
    let intents = json!([{ "type": "semantic", "search": "question" }]);
    assert_eq!(body, json!({ "includeActivity": true, "intents": intents }));
}

#[tokio::test]
async fn test_preview_options_allowed_with_preview_sdk() {
    let service = knowledge_service(&[], json!({}));
    let provider = agentic_preview(&service)
        .output(KnowledgeOutput::AnswerSynthesis)
        .effort(RetrievalEffort::Medium);
    let body = asked(&service, provider).await;
    assert_eq!(body["outputMode"], "answerSynthesis");
    assert_eq!(
        body["retrievalReasoningEffort"],
        json!({ "kind": "medium" })
    );
}

#[tokio::test]
async fn test_kb_creation_omits_preview_fields_on_stable_sdk() {
    for (version, is_there) in [("2026-04-01", false), (AGENTIC, true)] {
        let service = knowledge_service(&[], json!({}));
        asked(&service, from_index(connection(&service, version))).await;
        let made = &service.find("PUT", "knowledgebases('test-index-kb')")[0].body;
        assert_eq!(made.get("outputMode").is_some(), is_there);
        assert_eq!(made.get("retrievalReasoningEffort").is_some(), is_there);
    }
}

//! A question to a knowledge base.

use agent_framework_azure_ai_search::{
    KnowledgeOutput, KnowledgeSource, RetrievalEffort, SearchConnection,
};
use agent_framework_types::{Message, Role};
use serde_json::{Value, json};

use crate::support::context::{
    NOTHING, agentic, agentic_preview, answer, ask, from_index, knowledge_service, read_answer,
    retrieve_body, run_with,
};

fn text(text: &str) -> Value {
    answer(json!([{ "type": "text", "text": text }]), Value::Null)
}

fn texts(messages: &[Message]) -> Vec<String> {
    messages.iter().map(Message::text).collect()
}

#[tokio::test]
async fn test_minimal_reasoning_returns_results() {
    let service = knowledge_service(&[], text("Answer text"));
    let found = ask(&agentic(&service).build().unwrap(), "test query").await;
    assert_eq!(texts(&found), ["Answer text"]);
    assert_eq!(found[0].role, Role::ASSISTANT);
    let intents = json!([{ "type": "semantic", "search": "test query" }]);
    assert_eq!(retrieve_body(&service)["intents"], intents);
}

#[tokio::test]
async fn test_non_minimal_reasoning_uses_messages() {
    let service = knowledge_service(&[], text("Medium answer"));
    let provider = agentic_preview(&service).effort(RetrievalEffort::Medium);
    let input = vec![Message::user("question"), Message::assistant("answer")];
    let found = run_with(&provider.build().unwrap(), input).await.unwrap();
    assert_eq!(texts(&found)[1..], ["Medium answer"]);
    let body = retrieve_body(&service);
    let messages = json!([
        { "role": "user", "content": [{ "type": "text", "text": "question" }] },
        { "role": "assistant", "content": [{ "type": "text", "text": "answer" }] },
    ]);
    assert_eq!(body["messages"], messages);
    assert_eq!(body.get("intents"), None);
}

#[tokio::test]
async fn test_no_response_returns_default_message() {
    let found = read_answer(json!({ "response": [] })).await;
    assert_eq!(texts(&found), [NOTHING]);
}

#[tokio::test]
async fn test_empty_content_returns_default_message() {
    for content in [Value::Null, json!([])] {
        let found = read_answer(answer(content, Value::Null)).await;
        assert_eq!(texts(&found), [NOTHING]);
    }
}

#[tokio::test]
async fn test_answer_synthesis_output_mode() {
    let service = knowledge_service(&[], text("Synthesized answer"));
    let provider = agentic_preview(&service)
        .effort(RetrievalEffort::Low)
        .output(KnowledgeOutput::AnswerSynthesis);
    let found = ask(&provider.build().unwrap(), "query").await;
    assert_eq!(texts(&found), ["Synthesized answer"]);
    let body = retrieve_body(&service);
    assert_eq!(body["outputMode"], "answerSynthesis");
    assert_eq!(body["retrievalReasoningEffort"], json!({ "kind": "low" }));
}

#[tokio::test]
async fn test_content_without_text_excluded() {
    let content = json!([
        { "type": "text", "text": null },
        { "type": "text", "text": "" },
        { "type": "future", "value": 1 },
        { "type": "text", "text": "Good content" },
    ]);
    let found = read_answer(answer(content, Value::Null)).await;
    assert_eq!(found[0].contents.len(), 1);
    assert_eq!(texts(&found), ["Good content"]);
}

#[tokio::test]
async fn test_none_response_returns_default_message() {
    for answer in [json!({}), json!({ "response": null, "references": null })] {
        assert_eq!(texts(&read_answer(answer).await), [NOTHING]);
    }
}

/// Without this option the citations have no fields of their documents.
#[tokio::test]
async fn test_requests_reference_source_data_per_source() {
    let service = knowledge_service(&[("test-index-source", "searchIndex")], json!({}));
    ask(&agentic(&service).build().unwrap(), "query").await;
    let expected = json!([{
        "knowledgeSourceName": "test-index-source",
        "kind": "searchIndex",
        "includeReferenceSourceData": true,
    }]);
    assert_eq!(retrieve_body(&service)["knowledgeSourceParams"], expected);
}

#[tokio::test]
async fn test_no_source_params_when_no_sources() {
    let service = knowledge_service(&[], json!({}));
    ask(&agentic(&service).build().unwrap(), "query").await;
    assert_eq!(retrieve_body(&service).get("knowledgeSourceParams"), None);
}

#[tokio::test]
async fn test_existing_mixed_source_kb_preserves_source_kinds() {
    let sources = [
        ("web-source", "web"),
        ("index-source", "searchIndex"),
        ("unknown-source", "futureKind"),
    ];
    let service = knowledge_service(&sources, json!({}));
    ask(&agentic(&service).build().unwrap(), "query").await;
    let body = retrieve_body(&service);
    let sent = body["knowledgeSourceParams"].as_array().unwrap().iter();
    let sent = sent.map(|sent| (sent["knowledgeSourceName"].as_str(), sent["kind"].as_str()));
    let expected = sources.map(|(name, kind)| (Some(name), Some(kind)));
    assert_eq!(sent.collect::<Vec<_>>(), expected);
}

#[tokio::test]
async fn test_existing_kb_applies_knowledge_source_param_overrides() {
    let sources = [("web-source", "web"), ("index-source", "searchIndex")];
    let service = knowledge_service(&sources, json!({}));
    let own = KnowledgeSource::new("index-source", "searchIndex");
    let more = KnowledgeSource::new("extra-source", "searchIndex").include_source_data(false);
    let provider = agentic(&service)
        .source(own.with("filterAddOn", "category eq 'docs'"))
        .source(more);
    ask(&provider.build().unwrap(), "query").await;
    let expected = json!([
        { "knowledgeSourceName": "web-source", "includeReferenceSourceData": true, "kind": "web" },
        {
            "knowledgeSourceName": "index-source",
            "filterAddOn": "category eq 'docs'",
            "kind": "searchIndex",
            "includeReferenceSourceData": true,
        },
        {
            "knowledgeSourceName": "extra-source",
            "includeReferenceSourceData": false,
            "kind": "searchIndex",
        },
    ]);
    assert_eq!(retrieve_body(&service)["knowledgeSourceParams"], expected);
}

#[tokio::test]
async fn test_index_backed_kb_applies_knowledge_source_param_overrides() {
    let service = knowledge_service(&[], json!({}));
    let own = KnowledgeSource::new("test-index-source", "searchIndex");
    let provider = from_index(SearchConnection::over(service.clone()))
        .source(own.with("filterAddOn", "category eq 'docs'"));
    ask(&provider.build().unwrap(), "query").await;
    let expected = json!([{
        "knowledgeSourceName": "test-index-source",
        "filterAddOn": "category eq 'docs'",
        "kind": "searchIndex",
        "includeReferenceSourceData": true,
    }]);
    assert_eq!(retrieve_body(&service)["knowledgeSourceParams"], expected);
}

/// Two runs at the same time read the knowledge base once, and both send all sources.
#[tokio::test]
async fn test_concurrent_existing_kb_initialization_publishes_complete_source_params() {
    let sources = [("web-source", "web"), ("index-source", "searchIndex")];
    let service = knowledge_service(&sources, json!({}));
    let provider = agentic(&service).build().unwrap();
    tokio::join!(ask(&provider, "one"), ask(&provider, "two"));
    assert_eq!(service.find("GET", "knowledgebases('kb')").len(), 1);
    let asked = service.find("POST", "/retrieve");
    assert_eq!(asked.len(), 2);
    for asked in asked {
        let sent = asked.body["knowledgeSourceParams"]
            .as_array()
            .unwrap()
            .clone();
        let kinds: Vec<_> = sent.iter().map(|sent| sent["kind"].as_str()).collect();
        assert_eq!(kinds, [Some("web"), Some("searchIndex")]);
    }
}

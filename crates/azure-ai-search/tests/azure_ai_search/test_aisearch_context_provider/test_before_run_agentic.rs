//! Which messages a knowledge base gets, and in whose name.

use agent_framework_azure_ai_search::{KnowledgeBaseContext, RetrievalEffort, SearchConnection};
use agent_framework_types::{Content, ErrorKind, Message, Role};
use agent_framework_vectors::testing::FakeService;
use serde_json::{Value, json};

use crate::support::Person;
use crate::support::context::{
    AGENTIC, NoToken, PROMPT, agentic, agentic_preview, answer, connection, documents, image,
    knowledge_service, pdf, retrieve_body, run_with, says, semantic,
};

const IDENTITY: &str = "x-ms-query-source-authorization";
const EFFORTS: [RetrievalEffort; 2] = [RetrievalEffort::Low, RetrievalEffort::Medium];

fn question() -> Vec<Message> {
    vec![Message::user("agentic question")]
}

#[tokio::test]
async fn test_image_only_messages_reach_agentic_retrieval() {
    let uri = || image("https://example.com/photo.png");
    let kinds = [
        vec![uri()],
        vec![Content::data(b"\x89PNG", "image/png")],
        vec![Content::text("   "), uri()],
    ];
    for effort in EFFORTS {
        for role in [Role::USER, Role::ASSISTANT] {
            for contents in kinds.clone() {
                let expected = contents.last().unwrap().as_media().unwrap().uri.clone();
                let service = knowledge_service(&[], json!({}));
                let provider = agentic_preview(&service).effort(effort).build().unwrap();
                let input = vec![Message::new(role.clone(), contents)];
                run_with(&provider, input).await.unwrap();
                let messages = &retrieve_body(&service)["messages"];
                assert_eq!(messages.as_array().unwrap().len(), 1);
                assert_eq!(messages[0]["role"], role.as_str());
                let content = messages[0]["content"].as_array().unwrap();
                assert_eq!(content.last().unwrap()["image"]["url"], expected);
            }
        }
    }
}

#[tokio::test]
async fn test_latest_image_counts_toward_agentic_message_history() {
    let latest = "https://example.com/latest.png";
    for count in [1, 2] {
        let service = knowledge_service(&[], json!({}));
        let provider = agentic_preview(&service)
            .effort(RetrievalEffort::Medium)
            .history(count)
            .build()
            .unwrap();
        let input = vec![
            Message::user("previous question"),
            Message::system("system instructions"),
            says(Role::USER, image(latest)),
            Message::user("   "),
            says(Role::USER, pdf()),
        ];
        run_with(&provider, input).await.unwrap();
        let all = json!([
            { "role": "user", "content": [{ "type": "text", "text": "previous question" }] },
            { "role": "user", "content": [{ "type": "image", "image": { "url": latest } }] },
        ]);
        let expected = &all.as_array().unwrap()[2 - count..];
        assert_eq!(retrieve_body(&service)["messages"], json!(expected));
    }
}

#[tokio::test]
async fn test_text_based_modes_ignore_image_only_input() {
    let input = || vec![says(Role::USER, image("https://example.com/photo.png"))];
    let service = knowledge_service(&[], json!({}));
    let provider = agentic(&service).build().unwrap();
    assert_eq!(run_with(&provider, input()).await.unwrap().len(), 0);
    assert!(service.seen().is_empty());
    let service = documents(vec![json!({ "content": "text" })]);
    let provider = semantic(&service).build().unwrap();
    assert_eq!(run_with(&provider, input()).await.unwrap().len(), 0);
    assert!(service.seen().is_empty());
}

#[tokio::test]
async fn test_agentic_unsupported_messages_do_not_trigger_retrieval() {
    let inputs = [
        says(Role::SYSTEM, image("https://example.com/a.png")),
        says(Role::USER, pdf()),
        Message::user("   "),
        Message::new(Role::USER, Vec::new()),
    ];
    for effort in [RetrievalEffort::Minimal, EFFORTS[0], EFFORTS[1]] {
        for input in inputs.clone() {
            let service = FakeService::unused();
            let provider = agentic_preview(&service).effort(effort).build().unwrap();
            assert_eq!(run_with(&provider, vec![input]).await.unwrap().len(), 0);
            assert!(service.seen().is_empty());
        }
    }
}

/// A provider that reads in the name of a person.
fn for_person(service: &FakeService, api_version: &str, person: &Person) -> KnowledgeBaseContext {
    let connection = connection(service, api_version).for_person(person.clone());
    let provider = KnowledgeBaseContext::builder(connection).knowledge_base_name("kb");
    provider.build().unwrap()
}

#[tokio::test]
async fn test_query_source_credential_requires_preview_sdk_before_transport() {
    let (service, person) = (FakeService::unused(), Person::new("user-token"));
    let provider = for_person(&service, "2026-04-01", &person);
    let error = run_with(&provider, question()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Unsupported);
    assert!(error.to_string().contains("query_identity"), "{error}");
    assert!(service.seen().is_empty());
    assert_eq!(person.asked(), 0);
}

#[tokio::test]
async fn test_query_source_credential_is_serialized_as_http_header() {
    let (service, person) = (knowledge_service(&[], json!({})), Person::new("user-token"));
    let provider = for_person(&service, AGENTIC, &person);
    run_with(&provider, question()).await.unwrap();
    // Only the question is in the name of the person.
    let seen = service.seen();
    let headers: Vec<_> = seen.iter().map(|seen| seen.header(IDENTITY)).collect();
    assert_eq!(headers, ["", "user-token"]);
}

#[tokio::test]
async fn test_query_source_token_failure_happens_before_knowledge_base_access() {
    let service = FakeService::unused();
    let connection = connection(&service, AGENTIC).for_person(NoToken);
    let provider = KnowledgeBaseContext::builder(connection).knowledge_base_name("kb");
    let error = run_with(&provider.build().unwrap(), question()).await;
    let error = crate::support::log(&error.unwrap_err());
    assert!(error.contains("token acquisition failed"), "{error}");
    assert!(service.seen().is_empty());
}

#[tokio::test]
async fn test_without_query_source_credential_omits_authorization() {
    let service = knowledge_service(&[], json!({}));
    let connection: SearchConnection = connection(&service, AGENTIC);
    let provider = KnowledgeBaseContext::builder(connection).knowledge_base_name("kb");
    run_with(&provider.build().unwrap(), question())
        .await
        .unwrap();
    assert!(
        service
            .seen()
            .iter()
            .all(|seen| seen.header(IDENTITY).is_empty())
    );
}

/// Each question asks for the token again: it can change.
#[tokio::test]
async fn test_sync_query_source_credential_is_forwarded_to_retrieval() {
    let (service, person) = (knowledge_service(&[], json!({})), Person::new("first"));
    let provider = for_person(&service, AGENTIC, &person);
    run_with(&provider, question()).await.unwrap();
    person.change("second");
    run_with(&provider, question()).await.unwrap();
    assert_eq!(person.asked(), 2);
    let asked = service.find("POST", "/retrieve");
    let headers: Vec<_> = asked.iter().map(|seen| seen.header(IDENTITY)).collect();
    assert_eq!(headers, ["first", "second"]);
}

#[tokio::test]
async fn test_agentic_mode_calls_agentic_search() {
    let text = json!([{ "type": "text", "text": "agentic result" }]);
    let service = knowledge_service(&[], answer(text, Value::Null));
    let provider = agentic(&service).history(5).build().unwrap();
    let found = run_with(&provider, question()).await.unwrap();
    let texts: Vec<_> = found.iter().map(Message::text).collect();
    assert_eq!(texts, [PROMPT, "agentic result"]);
}

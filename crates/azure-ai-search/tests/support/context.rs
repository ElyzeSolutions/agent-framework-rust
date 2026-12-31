//! Runs and services for the tests of the context providers.

use agent_framework_azure_ai_search::{
    AzureSearchContext, AzureSearchContextBuilder, KnowledgeBaseContext,
    KnowledgeBaseContextBuilder, KnowledgeModel, SearchConnection,
};
use agent_framework_core::{ContextProvider, Turn};
use agent_framework_transport::{BearerToken, BoxFuture};
use agent_framework_types::{Annotation, Content, Message, Result, Role};
use agent_framework_vectors::testing::{Answer, FakeService};
use serde_json::{Value, json};
use std::sync::Arc;

use super::{rows, version};

/// The first preview version with all functions of a knowledge base.
pub const AGENTIC: &str = "2026-05-01-preview";
pub const PROMPT: &str = "Use the following context to answer the question:";
pub const ID: &str = "azure_ai_search";
pub const NOTHING: &str = "No results found from Knowledge Base.";

pub fn turn(input: Vec<Message>) -> Turn {
    let mut turn = Turn::default();
    turn.input = input;
    turn
}

pub fn image(uri: &str) -> Content {
    Content::uri(uri, Some("image/png")).unwrap()
}

pub fn pdf() -> Content {
    Content::uri("https://example.com/a.pdf", Some("application/pdf")).unwrap()
}

pub fn says(role: Role, content: Content) -> Message {
    Message::new(role, vec![content])
}

/// Runs a provider with these messages, and gives what it added. The first one is the prompt.
pub async fn run_with(
    provider: &impl ContextProvider,
    input: Vec<Message>,
) -> Result<Vec<Message>> {
    let mut turn = turn(input);
    provider.before_run(&mut turn).await?;
    let context = turn.take_context();
    let own = context.into_iter().filter(|(id, _)| **id == *provider.id());
    Ok(own.flat_map(|(_, messages)| messages).collect())
}

/// Asks a question. It gives what the provider found, without the prompt.
pub async fn ask(provider: &impl ContextProvider, question: &str) -> Vec<Message> {
    let mut found = run_with(provider, vec![Message::user(question)])
        .await
        .unwrap();
    if !found.is_empty() {
        assert_eq!(found.remove(0).text(), PROMPT);
    }
    found
}

/// A service with one index. A search finds these documents.
pub fn index_service(index: Value, documents: Vec<Value>) -> FakeService {
    FakeService::new(move |seen| {
        if seen.method == "GET" {
            Answer::Json(200, index.clone())
        } else {
            rows(&documents)
        }
    })
}

/// A service with an index that has no vectors.
pub fn documents(documents: Vec<Value>) -> FakeService {
    index_service(json!({ "fields": [{ "name": "id" }] }), documents)
}

pub fn semantic(service: &FakeService) -> AzureSearchContextBuilder {
    AzureSearchContext::builder(SearchConnection::over(service.clone())).index_name("test-index")
}

/// The body of the only search.
pub fn search_body(service: &FakeService) -> Value {
    let seen = service.find("POST", "/docs/search.post.search");
    assert_eq!(seen.len(), 1);
    seen[0].body.clone()
}

/// A service with the knowledge base `kb`. The sources have a name and a kind.
pub fn knowledge_service(sources: &[(&str, &str)], answer: Value) -> FakeService {
    let sources: Vec<_> = sources
        .iter()
        .map(|(name, kind)| ((*name).to_owned(), (*kind).to_owned()))
        .collect();
    FakeService::new(move |seen| {
        if seen.path.ends_with("/retrieve") {
            return Answer::Json(200, answer.clone());
        }
        if seen.method != "GET" {
            return Answer::Json(201, json!({}));
        }
        if seen.path.starts_with("knowledgebases") {
            let names: Vec<_> = sources
                .iter()
                .map(|(name, _)| json!({ "name": name }))
                .collect();
            return Answer::Json(200, json!({ "name": "kb", "knowledgeSources": names }));
        }
        let find = |(name, _): &&(String, String)| seen.path.contains(&format!("('{name}')"));
        match sources.iter().find(find) {
            Some((name, kind)) => Answer::Json(200, json!({ "name": name, "kind": kind })),
            None => Answer::Json(404, json!({ "error": { "message": "not found" } })),
        }
    })
}

/// An answer with these parts of one message.
#[expect(clippy::needless_pass_by_value, reason = "it reads better in a test")]
pub fn answer(content: Value, references: Value) -> Value {
    json!({ "response": [{ "role": "assistant", "content": content }], "references": references })
}

pub fn connection(service: &FakeService, api_version: &str) -> SearchConnection {
    SearchConnection::over(service.clone()).api_version(version(api_version))
}

/// The knowledge base `kb`, with a stable version.
pub fn agentic(service: &FakeService) -> KnowledgeBaseContextBuilder {
    KnowledgeBaseContext::builder(SearchConnection::over(service.clone())).knowledge_base_name("kb")
}

/// The same with a preview version.
pub fn agentic_preview(service: &FakeService) -> KnowledgeBaseContextBuilder {
    KnowledgeBaseContext::builder(connection(service, AGENTIC)).knowledge_base_name("kb")
}

pub fn model() -> KnowledgeModel {
    KnowledgeModel::new("https://aoai.openai.azure.com", "gpt-4")
}

/// A new knowledge base from the index `test-index`.
pub fn from_index(connection: SearchConnection) -> KnowledgeBaseContextBuilder {
    KnowledgeBaseContext::builder(connection)
        .index_name("test-index")
        .model(model())
}

/// The body of the only question to a knowledge base.
pub fn retrieve_body(service: &FakeService) -> Value {
    let seen = service.find("POST", "/retrieve");
    assert_eq!(seen.len(), 1);
    seen[0].body.clone()
}

/// Asks a knowledge base that gives this answer.
pub async fn read_answer(answer: Value) -> Vec<Message> {
    let service = knowledge_service(&[], answer);
    ask(&agentic(&service).build().unwrap(), "query").await
}

/// The citations of an answer with these references.
pub async fn citations(references: Value) -> Vec<Annotation> {
    let text = json!([{ "type": "text", "text": "answer" }]);
    let found = read_answer(answer(text, references)).await;
    found[0].contents[0].annotations.clone().unwrap_or_default()
}

/// A credential that gives no token.
pub struct NoToken;

impl BearerToken for NoToken {
    fn token(&self) -> BoxFuture<'_, Result<Arc<str>, Box<dyn std::error::Error + Send + Sync>>> {
        Box::pin(async { Err("token acquisition failed".into()) })
    }
}

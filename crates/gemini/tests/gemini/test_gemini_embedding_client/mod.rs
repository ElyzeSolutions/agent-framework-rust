//! `packages/gemini/tests/gemini/test_gemini_embedding_client.py`

mod answers;
mod requests;
mod search;
mod settings;

use agent_framework_core::Environment;
use agent_framework_core::embedding::{EmbeddingClient, EmbeddingOptions, Embeddings, IntoInputs};
use agent_framework_core::types::{Content, ErrorKind, Result};
use agent_framework_gemini::embedding::{
    GeminiEmbeddingClient, GeminiEmbeddingClientBuilder, TaskType, together,
};
use http::StatusCode;
use serde_json::{Value, json};

use crate::service::{Answer, Service, run};

fn environment(variables: &[(&str, &str)]) -> Environment {
    let add = |all: Environment, (name, value): &(&str, &str)| all.with(*name, *value);
    variables.iter().fold(Environment::empty(), add)
}

fn builder_in(variables: &[(&str, &str)]) -> GeminiEmbeddingClientBuilder {
    GeminiEmbeddingClient::builder().environment(environment(variables))
}

/// A client that makes its own connection, which goes to this service.
fn own(builder: GeminiEmbeddingClientBuilder, service: &Service) -> Result<GeminiEmbeddingClient> {
    let service = service.clone();
    builder.connect_with(move |_| Ok(service)).build()
}

fn injected(service: &Service) -> GeminiEmbeddingClient {
    builder_in(&[]).transport(service.clone()).build().unwrap()
}

fn vertex(service: &Service) -> GeminiEmbeddingClient {
    let builder = builder_in(&[]).vertex_transport(service.clone());
    builder.build().unwrap()
}

fn task(task: TaskType) -> EmbeddingOptions {
    EmbeddingOptions::new().with("task_type", task)
}

fn query() -> EmbeddingOptions {
    task(TaskType::RetrievalQuery)
}

fn get(
    client: &GeminiEmbeddingClient,
    inputs: impl IntoInputs,
    options: &EmbeddingOptions,
) -> Result<Embeddings> {
    run(client.embed(&inputs.into_inputs(), options))
}

/// The client refuses the request with this text, and sends nothing.
fn assert_refused(inputs: impl IntoInputs, options: &EmbeddingOptions, text: &str) {
    let service = Service::default();
    let error = get(&injected(&service), inputs, options).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.message().contains(text), "{error}");
    assert_eq!(service.requests().len(), 0);
}

/// The answer of the service with these vectors.
fn vectors(vectors: Value) -> Value {
    let vectors = vectors.as_array().unwrap().iter();
    let embeddings: Vec<_> = vectors.map(|vector| json!({"values": vector})).collect();
    json!({"embeddings": embeddings})
}

fn body(answer: Value) -> Answer {
    Answer::Body(StatusCode::OK, answer.to_string())
}

/// The numbers of all vectors.
fn numbers(embeddings: &Embeddings) -> Value {
    let numbers = |item: &agent_framework_core::embedding::Embedding| {
        let numbers = item.vector.to_f32().unwrap();
        // The numbers of the tests have one decimal place.
        let numbers = numbers
            .iter()
            .map(|number| (f64::from(*number) * 10.0).round() / 10.0);
        Value::from(numbers.collect::<Vec<_>>())
    };
    embeddings.items.iter().map(numbers).collect()
}

/// The texts in one request to the Developer API.
fn texts(body: &Value) -> Vec<&str> {
    let requests = body["requests"].as_array().unwrap().iter();
    let text = |request: &'_ Value| request["content"]["parts"][0]["text"].as_str().is_some();
    assert!(body["requests"].as_array().unwrap().iter().all(text));
    requests
        .map(|request| request["content"]["parts"][0]["text"].as_str().unwrap())
        .collect()
}

fn image() -> Content {
    Content::data(b"image", "image/png")
}

fn picture() -> Value {
    json!({"inlineData": {"data": "aW1hZ2U=", "mimeType": "image/png"}})
}

fn captioned(caption: &str) -> Content {
    together([Content::text(caption), image()]).unwrap()
}

const DEVELOPER: &str = "https://generativelanguage.googleapis.com";
const VERTEX: &str = "https://aiplatform.googleapis.com";

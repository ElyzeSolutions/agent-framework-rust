//! Clients of the Embeddings API without a service.

use agent_framework_core::embedding::{EmbeddingClient as _, EmbeddingOptions, Embeddings};
use agent_framework_core::types::{Content, Result};
use agent_framework_openai::client::Environment;
use agent_framework_openai::embeddings::{OpenAiEmbeddingClient, OpenAiEmbeddingClientBuilder};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use http::StatusCode;
use serde_json::{Value, json};

use crate::requests::{Service, run};

pub const MODEL: &str = "text-embedding-3-small";

/// A builder that sees no variable of this machine.
pub fn builder() -> OpenAiEmbeddingClientBuilder {
    OpenAiEmbeddingClient::builder().environment(Environment::empty())
}

/// A client of this service.
pub fn client_of(service: &Service) -> OpenAiEmbeddingClient {
    let builder = builder().model(MODEL).transport(service.clone());
    builder.build().unwrap()
}

/// A service that gives the same answer to each request.
pub fn service(answer: &Value) -> Service {
    Service::with(StatusCode::OK, answer)
}

/// An answer with these vectors, in the form that the service chose.
pub fn answer(vectors: &[Value]) -> Value {
    let item = |(index, vector): (usize, &Value)| json!({"object": "embedding", "index": index, "embedding": vector});
    json!({
        "object": "list",
        "data": vectors.iter().enumerate().map(item).collect::<Vec<_>>(),
        "model": MODEL,
        "usage": {"prompt_tokens": 5, "total_tokens": 5},
    })
}

/// The numbers as the service writes them in the form `base64`.
pub fn encoded(numbers: &[f32]) -> String {
    let bytes: Vec<_> = numbers.iter().flat_map(|it| it.to_le_bytes()).collect();
    STANDARD.encode(bytes)
}

/// Asks for the vectors of these texts.
pub fn embed(
    client: &OpenAiEmbeddingClient,
    texts: &[&str],
    options: &EmbeddingOptions,
) -> Result<Embeddings> {
    let inputs: Vec<_> = texts.iter().map(|text| Content::text(*text)).collect();
    run(client.embed(&inputs, options))
}

/// The answer of a service to so many texts, without options.
pub fn read(body: &Value, texts: usize) -> Result<Embeddings> {
    let client = client_of(&service(body));
    embed(&client, &vec!["test"; texts], &EmbeddingOptions::new())
}

/// The body of a request for one text.
pub fn body_of(options: &EmbeddingOptions) -> Value {
    let service = service(&answer(&[json!([0.1])]));
    embed(&client_of(&service), &["test"], options).unwrap();
    service.body()
}

pub fn numbers(embeddings: &Embeddings) -> Vec<Vec<f32>> {
    let numbers = embeddings.iter().map(|it| it.vector.to_f32().unwrap());
    numbers.collect()
}

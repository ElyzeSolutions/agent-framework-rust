//! Embedding clients without a service.

use std::sync::{Arc, Mutex};

use agent_framework_core::Environment;
use agent_framework_core::embedding::{EmbeddingClient as _, EmbeddingOptions, Embeddings};
use agent_framework_core::types::{Content, Result};
use agent_framework_foundry::{FoundryEmbeddingClient, FoundryEmbeddingClientBuilder};
use agent_framework_openai::client::{CredentialError, TokenCredential};
use agent_framework_transport::BoxFuture;
use http::{HeaderMap, HeaderValue, StatusCode};
use serde_json::{Value, json};

use crate::requests::{Service, run};

/// A Foundry Models endpoint that nobody has.
pub const MODELS: &str = "https://test.services.ai.azure.com/models";

/// The answer with these vectors, each with its number.
pub fn vectors(vectors: &[(usize, &[f64])]) -> Service {
    let item = |(index, vector): &(usize, &[f64])| json!({"object": "embedding", "index": index, "embedding": vector});
    let data: Vec<_> = vectors.iter().map(item).collect();
    let usage = json!({"prompt_tokens": 10, "total_tokens": 10});
    let answer = json!({"object": "list", "data": data, "model": "test-model", "usage": usage});
    Service::with(StatusCode::OK, &answer)
}

pub fn one() -> Service {
    vectors(&[(0, &[0.5, 0.25, 2.0])])
}

/// The addresses that a client opened.
#[derive(Clone, Default)]
pub struct Opened(Arc<Mutex<Vec<String>>>);

impl Opened {
    pub fn all(&self) -> Vec<String> {
        self.0.lock().unwrap().clone()
    }
}

/// A builder that sees only these variables, and sends to this service.
pub fn alone(
    service: &Service,
    variables: &[(&str, &str)],
) -> (FoundryEmbeddingClientBuilder, Opened) {
    let environment = variables
        .iter()
        .fold(Environment::empty(), |known, (name, value)| {
            known.with(*name, *value)
        });
    let opened = Opened::default();
    let (service, seen) = (service.clone(), opened.clone());
    let builder = FoundryEmbeddingClient::builder().environment(environment);
    let builder = builder.connect_with(move |address| {
        seen.0.lock().unwrap().push(address.to_owned());
        Ok(service.clone())
    });
    (builder, opened)
}

/// A client of a Foundry Models endpoint with a key.
pub fn models(service: &Service) -> FoundryEmbeddingClient {
    let builder = alone(service, &[]).0.model("test-model");
    builder
        .endpoint(MODELS)
        .api_key("test-key")
        .build()
        .unwrap()
}

/// Gives the token `secret` for each scope and remembers the scopes.
#[derive(Clone, Default)]
pub struct Scopes(Arc<Mutex<Vec<String>>>);

impl Scopes {
    pub fn all(&self) -> Vec<String> {
        self.0.lock().unwrap().clone()
    }
}

impl TokenCredential for Scopes {
    fn token<'a>(&'a self, scope: &'a str) -> BoxFuture<'a, Result<String, CredentialError>> {
        self.0.lock().unwrap().push(scope.to_owned());
        Box::pin(async { Ok("secret".to_owned()) })
    }
}

pub fn embed(client: &FoundryEmbeddingClient, texts: &[&str]) -> Result<Embeddings> {
    embed_with(client, texts, &EmbeddingOptions::new())
}

pub fn embed_with(
    client: &FoundryEmbeddingClient,
    texts: &[&str],
    options: &EmbeddingOptions,
) -> Result<Embeddings> {
    let texts: Vec<_> = texts.iter().map(|text| Content::text(*text)).collect();
    run(client.embed(&texts, options))
}

/// The vectors as numbers that a test can compare.
pub fn numbers(found: &Embeddings) -> Vec<Vec<f32>> {
    found.iter().map(|it| it.vector.to_f32().unwrap()).collect()
}

/// The fields of the request without the inputs.
pub fn fields(service: &Service) -> Value {
    let mut body = service.body();
    body.as_object_mut().unwrap().remove("input");
    body
}

pub fn headers(pairs: &[(&'static str, &'static str)]) -> HeaderMap {
    let pairs = pairs.iter().copied();
    pairs
        .map(|(name, value)| (name.parse().unwrap(), HeaderValue::from_static(value)))
        .collect()
}

/// Options with all fields that Foundry knows.
pub fn all_options(model: &str, dimensions: usize, more: Value) -> EmbeddingOptions {
    EmbeddingOptions::new()
        .model(model)
        .dimensions(dimensions)
        .with("input_type", "document")
        .with("encoding_format", "float")
        .with("extra_parameters", more)
}

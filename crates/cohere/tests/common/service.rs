//! A service without a network, and what the client sends to it.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_framework_cohere::{Builder, Cohere, CohereEmbeddingClient, Foundry};
use agent_framework_core::embedding::{EmbeddingClient as _, EmbeddingOptions, Embeddings};
use agent_framework_core::types::{Content, Result};
use agent_framework_core::{Environment, embedding::IntoInputs};
use agent_framework_transport::{
    Body, BoxFuture, Transport, TransportError, TransportRequest, TransportResponse,
};
use http::{HeaderMap, StatusCode};
use serde_json::{Value, json};

type Answers = dyn Fn(&TransportRequest) -> TransportResponse + Send + Sync;

pub const PNG: &[u8] = b"\x89PNG\r\n\x1a\nfake";

/// Writes down each request and answers it.
#[derive(Clone)]
pub struct Service {
    seen: Arc<Mutex<Vec<TransportRequest>>>,
    answers: Arc<Answers>,
}

impl Service {
    pub fn new(
        answers: impl Fn(&TransportRequest) -> TransportResponse + Send + Sync + 'static,
    ) -> Self {
        Self {
            seen: Arc::default(),
            answers: Arc::new(answers),
        }
    }

    /// One vector for each input.
    pub fn good() -> Self {
        Self::new(|request| {
            let inputs = body(request)["inputs"].as_array().unwrap().len();
            let vectors: Vec<_> = (0..inputs).map(|it| json!([it, 0.2])).collect();
            answer(200, &vectors_of(&vectors.into()))
        })
    }

    /// Always the same.
    pub fn with(status: u16, body: Value) -> Self {
        Self::new(move |_| answer(status, &body))
    }

    pub fn requests(&self) -> Vec<TransportRequest> {
        self.seen.lock().unwrap().clone()
    }

    pub fn bodies(&self) -> Vec<Value> {
        self.requests().iter().map(body).collect()
    }
}

fn body(request: &TransportRequest) -> Value {
    serde_json::from_slice(&request.body).unwrap()
}

pub fn answer(status: u16, body: &Value) -> TransportResponse {
    let status = StatusCode::from_u16(status).unwrap();
    TransportResponse::new(status, HeaderMap::new(), Body::full(body.to_string()))
}

pub fn vectors_of(vectors: &Value) -> Value {
    json!({
        "id": "embed-1",
        "response_type": "embeddings_by_type",
        "embeddings": {"float": vectors},
        "meta": {"billed_units": {"input_tokens": 3, "image_tokens": 5, "images": 1}},
    })
}

impl Transport for Service {
    fn send(
        &self,
        request: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
        let answer = (self.answers)(&request);
        self.seen.lock().unwrap().push(request);
        Box::pin(async { Ok(answer) })
    }

    fn server_address(&self) -> Option<&str> {
        Some("cohere.test")
    }
}

/// A builder that sees nothing of the process.
pub fn builder() -> Builder<Cohere> {
    CohereEmbeddingClient::builder().environment(Environment::empty())
}

pub fn foundry() -> Builder<Foundry> {
    let builder = CohereEmbeddingClient::foundry().environment(Environment::empty());
    builder.model("embed-v-4-0")
}

pub fn client_of(service: &Service) -> CohereEmbeddingClient {
    let builder = builder().model("embed-v4.0").transport(service.clone());
    builder.build().unwrap()
}

/// Gives up on a test that hangs.
pub async fn in_time<F: Future>(work: F) -> F::Output {
    let limited = tokio::time::timeout(Duration::from_secs(20), work);
    limited.await.expect("the test hangs")
}

pub async fn embed_with(
    client: &CohereEmbeddingClient,
    inputs: impl IntoInputs,
    options: EmbeddingOptions,
) -> Result<Embeddings> {
    in_time(client.embed(&inputs.into_inputs(), &options)).await
}

pub async fn embed(client: &CohereEmbeddingClient, inputs: impl IntoInputs) -> Result<Embeddings> {
    embed_with(client, inputs, EmbeddingOptions::new()).await
}

pub fn image() -> Content {
    Content::data(PNG, "image/png")
}

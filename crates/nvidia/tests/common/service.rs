//! A service without a network, and what the client sends to it.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_framework_core::Environment;
use agent_framework_core::embedding::{
    EmbeddingClient as _, EmbeddingOptions, Embeddings, IntoInputs,
};
use agent_framework_core::types::Result;
use agent_framework_nvidia::{Builder, NvidiaEmbeddingClient};
use agent_framework_transport::{
    Body, BoxFuture, Transport, TransportError, TransportRequest, TransportResponse,
};
use http::{HeaderMap, StatusCode};
use serde_json::{Value, json};

/// Gives an answer to the body of a request. The number counts the requests from 1.
type Answers = dyn Fn(usize, &Value) -> TransportResponse + Send + Sync;

/// Writes down each request and answers it.
#[derive(Clone)]
pub struct Service {
    seen: Arc<Mutex<Vec<TransportRequest>>>,
    answers: Arc<Answers>,
}

impl Service {
    pub fn new(
        answers: impl Fn(usize, &Value) -> TransportResponse + Send + Sync + 'static,
    ) -> Self {
        Self {
            seen: Arc::default(),
            answers: Arc::new(answers),
        }
    }

    /// Always the same.
    pub fn with(status: u16, body: Value) -> Self {
        Self::new(move |_, _| answer(status, &body))
    }

    /// Always one vector.
    pub fn one() -> Self {
        Self::with(200, payload(&[json!([0.1, 0.2, 0.3])], 4))
    }

    /// One vector for each text, with its number in all requests. One request can fail.
    pub fn counting(fails: Option<usize>) -> Self {
        let next = Mutex::new(0);
        Self::new(move |request, body| {
            if fails == Some(request) {
                let body = json!({"object": "error", "message": "rejected", "type": "invalid_request_error"});
                return answer(400, &body);
            }
            let count = body["input"].as_array().unwrap().len();
            let mut next = next.lock().unwrap();
            let vectors: Vec<_> = (*next..*next + count).map(|it| json!([it, 0, 0])).collect();
            *next += count;
            answer(200, &payload(&vectors, count))
        })
    }

    pub fn requests(&self) -> Vec<TransportRequest> {
        self.seen.lock().unwrap().clone()
    }

    pub fn bodies(&self) -> Vec<Value> {
        self.requests().iter().map(body).collect()
    }

    /// The texts of each request.
    pub fn batches(&self) -> Vec<Vec<String>> {
        let bodies = self.bodies().into_iter();
        bodies
            .map(|mut body| serde_json::from_value(body["input"].take()).unwrap())
            .collect()
    }

    pub fn sizes(&self) -> Vec<usize> {
        self.batches().iter().map(Vec::len).collect()
    }
}

fn body(request: &TransportRequest) -> Value {
    serde_json::from_slice(&request.body).unwrap()
}

pub fn answer(status: u16, body: &Value) -> TransportResponse {
    let status = StatusCode::from_u16(status).unwrap();
    TransportResponse::new(status, HeaderMap::new(), Body::full(body.to_string()))
}

pub fn payload(vectors: &[Value], tokens: usize) -> Value {
    let item =
        |(index, vector)| json!({"object": "embedding", "index": index, "embedding": vector});
    json!({
        "object": "list",
        "model": "test-model",
        "data": vectors.iter().enumerate().map(item).collect::<Vec<_>>(),
        "usage": {"prompt_tokens": tokens, "total_tokens": tokens},
    })
}

impl Transport for Service {
    fn send(
        &self,
        request: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
        let mut seen = self.seen.lock().unwrap();
        let answer = (self.answers)(seen.len() + 1, &body(&request));
        seen.push(request);
        Box::pin(async { Ok(answer) })
    }

    fn server_address(&self) -> Option<&str> {
        Some("injected")
    }
}

/// A builder that sees nothing of the process.
pub fn builder() -> Builder {
    NvidiaEmbeddingClient::builder().environment(Environment::empty())
}

/// A client that adds its own login.
pub fn client_of(service: &Service) -> NvidiaEmbeddingClient {
    let own = service.clone();
    let builder = builder().model("test-model").api_key("test-key");
    builder.connect_with(|_| Ok(own)).build().unwrap()
}

pub async fn embed_with(
    client: &NvidiaEmbeddingClient,
    inputs: impl IntoInputs,
    options: EmbeddingOptions,
) -> Result<Embeddings> {
    let inputs = inputs.into_inputs();
    let work = client.embed(&inputs, &options);
    let limited = tokio::time::timeout(Duration::from_secs(20), work);
    limited.await.expect("the test hangs")
}

pub async fn embed(client: &NvidiaEmbeddingClient, inputs: impl IntoInputs) -> Result<Embeddings> {
    embed_with(client, inputs, EmbeddingOptions::new()).await
}

pub fn texts(count: usize) -> Vec<String> {
    (0..count).map(|index| format!("text {index}")).collect()
}

pub fn passage() -> EmbeddingOptions {
    EmbeddingOptions::new().with("input_type", "passage")
}

//! The question for a vector.

use std::sync::{Arc, Mutex};

use agent_framework_core::BoxFuture;
use agent_framework_core::types::ErrorKind;
use agent_framework_cosmos::{Embedder, FoundryEmbedder, TokenCredential};
use agent_framework_transport::{
    Body, Transport, TransportError, TransportRequest, TransportResponse,
};
use http::{HeaderMap, StatusCode};
use serde_json::{Value, json};

#[derive(Clone)]
struct Model(Arc<Mutex<Vec<TransportRequest>>>, u16, &'static str);

impl Transport for Model {
    fn send(
        &self,
        request: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
        self.0.lock().unwrap().push(request);
        let status = StatusCode::from_u16(self.1).unwrap();
        let answer = TransportResponse::new(status, HeaderMap::new(), Body::full(self.2));
        Box::pin(async { Ok(answer) })
    }
}

struct Token;

impl TokenCredential for Token {
    fn token<'a>(
        &'a self,
        scope: &'a str,
    ) -> BoxFuture<'a, Result<String, Box<dyn std::error::Error + Send + Sync>>> {
        Box::pin(async move { Ok(format!("for {scope}")) })
    }
}

fn model(status: u16, answer: &'static str) -> (Model, FoundryEmbedder) {
    let model = Model(Arc::default(), status, answer);
    let embedder = FoundryEmbedder::over(Arc::new(model.clone()), "small", Arc::new(Token));
    (model, embedder.with_dimensions(2))
}

#[tokio::test]
async fn a_text_becomes_a_vector() {
    let (model, embedder) = model(200, r#"{"data":[{"embedding":[0.5,-1.0]}]}"#);
    let vector = embedder.embed("Hello").await.unwrap();
    assert_eq!(vector, [0.5, -1.0]);
    // A long text is cut between two letters.
    embedder.embed(&"é".repeat(5_000)).await.unwrap();
    let seen = model.0.lock().unwrap().clone();
    assert_eq!(seen[0].path, "openai/v1/embeddings");
    let token = &seen[0].headers["authorization"];
    assert_eq!(
        token,
        "Bearer for https://cognitiveservices.azure.com/.default"
    );
    assert!(token.is_sensitive());
    let body: Value = serde_json::from_slice(&seen[0].body).unwrap();
    assert_eq!(
        body,
        json!({ "model": "small", "input": ["Hello"], "dimensions": 2, "encoding_format": "base64" })
    );
    let long: Value = serde_json::from_slice(&seen[1].body).unwrap();
    assert_eq!(long["input"][0].as_str().unwrap().len(), 8_000);
}

#[tokio::test]
async fn no_vector_is_an_error() {
    for (status, answer) in [
        (500, "{}"),
        (200, "{}"),
        (200, r#"{"data":[]}"#),
        (200, "x"),
    ] {
        let error = model(status, answer).1.embed("Hello").await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Integration);
    }
}

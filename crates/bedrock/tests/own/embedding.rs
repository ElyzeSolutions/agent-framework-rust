//! Vectors: many requests for one list.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use agent_framework_bedrock::BedrockEmbeddingClient;
use agent_framework_bedrock::response::ServiceError;
use agent_framework_core::Environment;
use agent_framework_core::embedding::{
    EmbeddingClient as _, EmbeddingOptions, Embeddings, IntoInputs,
};
use agent_framework_core::types::{Content, ErrorKind, Result};
use agent_framework_transport::{
    BoxFuture, Transport, TransportError, TransportRequest, TransportResponse,
};
use http::StatusCode;
use serde_json::{Value, json};

use crate::service::{Service, in_time, ok};

fn client(transport: impl Transport + 'static) -> BedrockEmbeddingClient {
    let builder = BedrockEmbeddingClient::builder().environment(Environment::empty());
    let builder = builder.model("test-model").transport(transport);
    builder.build().unwrap()
}

async fn embed(client: &BedrockEmbeddingClient, inputs: &[Content]) -> Result<Embeddings> {
    let options = EmbeddingOptions::new();
    in_time(client.embed(inputs, &options)).await
}

fn texts(count: usize) -> Vec<Content> {
    let texts: Vec<_> = (0..count).map(|it| it.to_string()).collect();
    texts.into_inputs()
}

/// The later a text is, the faster is its answer.
#[derive(Clone, Default)]
struct Uneven {
    now: Arc<AtomicUsize>,
    most: Arc<AtomicUsize>,
}

impl Transport for Uneven {
    fn send(
        &self,
        request: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
        Box::pin(async move {
            let now = self.now.fetch_add(1, Ordering::Relaxed) + 1;
            self.most.fetch_max(now, Ordering::Relaxed);
            let body: Value = serde_json::from_slice(&request.body).unwrap();
            let number: u64 = body["inputText"].as_str().unwrap().parse().unwrap();
            tokio::time::sleep(Duration::from_millis(100 - number)).await;
            self.now.fetch_sub(1, Ordering::Relaxed);
            Ok(ok(json!({"embedding": [number]}).to_string()))
        })
    }
}

#[tokio::test(start_paused = true)]
async fn the_order_stays_and_not_all_requests_run_at_once() {
    let service = Uneven::default();
    let result = embed(&client(service.clone()), &texts(50)).await.unwrap();
    let first = |it: usize| result[it].vector.to_f32().unwrap()[0];
    assert!((0..50_u16).all(|it| (first(it.into()) - f32::from(it)).abs() < 0.1));
    assert_eq!(service.most.load(Ordering::Relaxed), 16);
    assert_eq!(result.usage, None, "the service counted nothing");
}

#[tokio::test]
async fn an_input_that_is_no_text_is_found_before_a_request() {
    let service = Service::json(json!({"embedding": [1.0]}));
    let mut inputs = texts(3);
    inputs.push(Content::data(b"x", "image/png"));
    let error = embed(&client(service.clone()), &inputs).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidType);
    assert!(service.requests().is_empty());
}

/// One request that fails is an error for all.
#[tokio::test]
async fn a_refusal_says_whose_mistake_it_is() {
    for (status, kind) in [
        (400, ErrorKind::IntegrationInvalidRequest),
        (403, ErrorKind::IntegrationInvalidAuth),
        (429, ErrorKind::Integration),
        (500, ErrorKind::Integration),
    ] {
        let service = Service::new(move |request| {
            let is_second = request.body.windows(3).any(|it| it == b"\"1\"");
            let mut answer = ok(json!({"embedding": [1.0]}).to_string());
            if is_second {
                answer.status = StatusCode::from_u16(status).unwrap();
            }
            answer
        });
        let error = embed(&client(service), &texts(3)).await.unwrap_err();
        assert_eq!(error.kind(), kind);
        let cause = error.downcast_ref::<ServiceError>().unwrap();
        assert_eq!(cause.status.unwrap().as_u16(), status);
    }
}

#[tokio::test]
async fn an_answer_without_a_vector_is_an_error() {
    for body in [
        json!({}),
        json!({"embedding": []}),
        json!({"embedding": ["1"]}),
    ] {
        let error = embed(&client(Service::json(body)), &texts(1)).await;
        assert_eq!(
            error.unwrap_err().kind(),
            ErrorKind::IntegrationInvalidResponse
        );
    }
}

/// The number is finite in the answer, and no 32 bit float can hold it.
#[tokio::test]
async fn a_number_that_is_too_large_is_an_error() {
    for number in [1e40, -1e300] {
        let service = Service::json(json!({"embedding": [1.0, number]}));
        let error = embed(&client(service), &texts(1)).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
    }
}

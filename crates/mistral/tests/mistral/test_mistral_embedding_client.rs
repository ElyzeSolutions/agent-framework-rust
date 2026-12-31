//! `packages/mistral/tests/mistral/test_mistral_embedding_client.py`

use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::embedding::{EmbeddingClient, EmbeddingOptions, Embeddings, IntoInputs};
use agent_framework_core::telemetry::FreshProcess;
use agent_framework_core::types::{Content, ErrorKind, Result, UsageDetails};
use agent_framework_core::{Environment, Secret};
use agent_framework_mistral::{MistralEmbeddingClient, MistralEmbeddingClientBuilder};
use agent_framework_transport::{
    BoxFuture, Transport, TransportError, TransportRequest, TransportResponse,
};
use http::StatusCode;
use http::header::AUTHORIZATION;
use serde_json::{Value, json};

use crate::service::{Answer, Server, run, whole_answer};

fn builder() -> MistralEmbeddingClientBuilder {
    let builder = MistralEmbeddingClient::builder().environment(Environment::empty());
    builder.model("mistral-embed")
}

fn from(variables: &[(&str, &str)]) -> Result<MistralEmbeddingClient> {
    let add = |all: Environment, (name, value): &(&str, &str)| all.with(*name, *value);
    let environment = variables.iter().fold(Environment::empty(), add);
    MistralEmbeddingClient::builder()
        .environment(environment)
        .build()
}

fn payload(vectors: Value, usage: Value) -> Value {
    let vectors = vectors.as_array().unwrap().iter().enumerate();
    let item =
        |(index, vector)| json!({"object": "embedding", "index": index, "embedding": vector});
    let data: Vec<_> = vectors.map(item).collect();
    json!({"id": "embed-id", "object": "list", "model": "mistral-embed", "data": data, "usage": usage})
}

fn one() -> Server {
    let usage = json!({"prompt_tokens": 5, "total_tokens": 5});
    Server::whole(payload(json!([[0.1, 0.2]]), usage))
}

fn try_get(
    server: &Server,
    inputs: impl IntoInputs,
    options: &EmbeddingOptions,
) -> Result<Embeddings> {
    let client = builder().transport(server.clone()).build().unwrap();
    run(client.embed(&inputs.into_inputs(), options))
}

fn get(server: &Server, inputs: impl IntoInputs, options: &EmbeddingOptions) -> Embeddings {
    try_get(server, inputs, options).unwrap()
}

fn numbers(embeddings: &Embeddings) -> Vec<Vec<f32>> {
    let items = embeddings.items.iter();
    items.map(|item| item.vector.to_f32().unwrap()).collect()
}

fn usage(input: i64, total: i64) -> UsageDetails {
    let usage = UsageDetails::new().with(UsageDetails::INPUT, input);
    usage.with(UsageDetails::TOTAL, total)
}

#[test]
fn test_mistral_embedding_construction() {
    let client = from(&[
        ("MISTRAL_EMBEDDING_MODEL", "mistral-embed"),
        ("MISTRAL_API_KEY", "test-key"),
    ]);
    assert_eq!(client.unwrap().model(), "mistral-embed");
}

#[test]
fn test_mistral_embedding_construction_with_params() {
    for key in [
        Secret::from("test-key"),
        Secret::from("test-key".to_owned()),
    ] {
        let server = one();
        let transport = server.clone();
        let client = builder().api_key(key).connect_with(move |_| Ok(transport));
        let client = client.build().unwrap();
        assert_eq!(client.model(), "mistral-embed");
        run(client.embed(&"hello".into_inputs(), &EmbeddingOptions::new())).unwrap();
        let request = server.request();
        assert_eq!(request.call.idle_timeout, Some(Duration::from_secs(60)));
        assert_eq!(request.headers[AUTHORIZATION], "Bearer test-key");
    }
}

#[test]
fn test_mistral_embedding_construction_with_server_url() {
    let client = builder()
        .api_key("test-key")
        .server_url("https://custom.mistral.ai");
    let client = client.connect_with(|address| {
        assert_eq!(address, "https://custom.mistral.ai");
        Ok(Server::default())
    });
    let client = client.build().unwrap();
    assert_eq!(client.model(), "mistral-embed");
    assert_eq!(client.service_url(), "https://custom.mistral.ai");
}

#[test]
fn test_mistral_embedding_construction_with_http_client() {
    let server = one();
    get(&server, "hello", &EmbeddingOptions::new());
    assert_eq!(server.requests().len(), 1);
}

/// A program that has a connection already gives it as a transport.
#[test]
fn test_mistral_embedding_client_param_accepts_sdk_client() {
    let usage_sent = json!({"prompt_tokens": 3, "total_tokens": 3});
    let server = Server::whole(payload(json!([[0.1, 0.2]]), usage_sent));
    let result = get(&server, ["hello"], &EmbeddingOptions::new().dimensions(2));
    assert_eq!(numbers(&result), [[0.1, 0.2]]);
    assert_eq!(result.usage, Some(usage(3, 3)));
    let expected = json!({"model": "mistral-embed", "input": ["hello"], "output_dimension": 2});
    assert_eq!(server.bodies(), [expected]);
}

#[test]
fn test_mistral_embedding_construction_missing_model_raises() {
    let error = from(&[("MISTRAL_API_KEY", "test-key")]).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::SettingNotFound);
}

#[test]
fn test_mistral_embedding_construction_missing_api_key_raises() {
    let error = from(&[("MISTRAL_EMBEDDING_MODEL", "mistral-embed")]).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::SettingNotFound);
}

#[test]
fn test_mistral_embedding_service_url() {
    let client = builder().api_key("test-key").build().unwrap();
    assert_eq!(client.service_url(), "https://api.mistral.ai");
}

#[test]
fn test_mistral_embedding_service_url_custom() {
    let client = builder()
        .api_key("test-key")
        .server_url("https://custom.mistral.ai");
    assert_eq!(
        client.build().unwrap().service_url(),
        "https://custom.mistral.ai"
    );
}

/// A transport of the program with an address, whose life the test sees.
struct Own(#[expect(dead_code, reason = "only its life counts")] Arc<()>);

impl Transport for Own {
    fn send(
        &self,
        _: TransportRequest,
    ) -> BoxFuture<'_, std::result::Result<TransportResponse, TransportError>> {
        unreachable!("nothing is sent")
    }

    fn server_address(&self) -> Option<&str> {
        Some("custom.mistral.ai")
    }
}

#[test]
fn test_mistral_embedding_injected_sdk_client_endpoint_wins_over_configured_server_url() {
    let variables = Environment::empty().with("MISTRAL_SERVER_URL", "https://env.example");
    let from_environment = builder().environment(variables);
    let explicit = builder().server_url("https://explicit.example");
    for client in [from_environment, explicit] {
        let client = client.transport(Own(Arc::default())).build().unwrap();
        assert_eq!(client.service_url(), "https://custom.mistral.ai");
    }
}

#[test]
fn test_mistral_embedding_close_only_closes_owned_client() {
    let alive = Arc::new(());
    let own = Own(Arc::clone(&alive));
    let owned = builder().api_key("test-key").connect_with(move |_| Ok(own));
    drop(owned.build().unwrap());
    assert_eq!(Arc::strong_count(&alive), 1);

    let shared = Arc::new(Own(Arc::clone(&alive)));
    drop(builder().transport(Arc::clone(&shared)).build().unwrap());
    assert_eq!(Arc::strong_count(&alive), 2);
}

#[test]
fn test_mistral_embedding_marks_feature_used() {
    let process = FreshProcess::start();
    get(&one(), ["hello"], &EmbeddingOptions::new());
    assert_eq!(process.token().as_deref(), Some("v1.1000000000000000"));
}

#[test]
fn test_mistral_embedding_get_embeddings() {
    let usage_sent = json!({"prompt_tokens": 10, "total_tokens": 10});
    let server = Server::whole(payload(
        json!([[0.1, 0.2, 0.3], [0.4, 0.5, 0.6]]),
        usage_sent,
    ));
    let result = get(&server, ["hello", "world"], &EmbeddingOptions::new());
    assert_eq!(numbers(&result), [[0.1, 0.2, 0.3], [0.4, 0.5, 0.6]]);
    assert_eq!(result.items[0].model.as_deref(), Some("mistral-embed"));
    assert_eq!(result.usage, Some(usage(10, 10)));
    assert_eq!(server.request().path, "v1/embeddings");
    let expected = json!({"model": "mistral-embed", "input": ["hello", "world"]});
    assert_eq!(server.bodies(), [expected]);
}

#[test]
fn test_mistral_embedding_preserves_injected_http_client_timeout() {
    let server = one();
    get(&server, "hello", &EmbeddingOptions::new());
    assert_eq!(server.request().call.idle_timeout, None);
}

#[test]
fn test_mistral_embedding_get_embeddings_empty_input() {
    let server = Server::default();
    let result = get(&server, Vec::<Content>::new(), &EmbeddingOptions::new());
    assert_eq!(result.items.len(), 0);
    assert_eq!(server.requests().len(), 0);
}

#[test]
fn test_mistral_embedding_get_embeddings_with_dimensions() {
    let server = one();
    let result = get(&server, "hello", &EmbeddingOptions::new().dimensions(512));
    assert_eq!(result.items.len(), 1);
    let expected = json!({"model": "mistral-embed", "input": ["hello"], "output_dimension": 512});
    assert_eq!(server.bodies(), [expected]);
}

#[test]
fn test_mistral_embedding_get_embeddings_model_override() {
    let mut answer = payload(json!([[0.1, 0.2, 0.3]]), json!({}));
    answer["model"] = "custom-embed".into();
    let server = Server::whole(answer);
    let result = get(
        &server,
        "hello",
        &EmbeddingOptions::new().model("custom-embed"),
    );
    assert_eq!(result.items.len(), 1);
    assert_eq!(result.items[0].model.as_deref(), Some("custom-embed"));
    let expected = json!({"model": "custom-embed", "input": ["hello"]});
    assert_eq!(server.bodies(), [expected]);
}

#[test]
fn test_mistral_embedding_get_embeddings_no_usage() {
    let server = Server::whole(payload(json!([[0.1, 0.2, 0.3]]), json!({})));
    let result = get(&server, "hello", &EmbeddingOptions::new());
    assert_eq!(result.items.len(), 1);
    assert_eq!(result.usage, None);
}

/// The kind and the text of the error for this answer.
fn error(answer: Answer) -> (ErrorKind, String) {
    let error = try_get(&Server::new([answer]), "hello", &EmbeddingOptions::new()).unwrap_err();
    (error.kind(), error.message().to_owned())
}

#[test]
fn test_mistral_embedding_http_error_wrapped() {
    for (status, expected) in [
        (StatusCode::UNAUTHORIZED, ErrorKind::IntegrationInvalidAuth),
        (
            StatusCode::BAD_REQUEST,
            ErrorKind::IntegrationInvalidRequest,
        ),
        (StatusCode::INTERNAL_SERVER_ERROR, ErrorKind::Integration),
    ] {
        let body = json!({"message": "request failed"}).to_string();
        let (kind, text) = error(Answer::Body(status, body));
        assert_eq!(kind, expected);
        assert!(text.contains(&format!("status {}", status.as_u16())));
    }
}

#[test]
fn test_mistral_embedding_network_error_wrapped() {
    let (kind, text) = error(Answer::Lost("offline"));
    assert_eq!(kind, ErrorKind::Integration);
    assert!(text.contains("Mistral embeddings request failed"));
}

#[test]
fn test_mistral_embedding_invalid_payload_wrapped() {
    for answer in [
        Answer::Body(StatusCode::OK, "{".into()),
        whole_answer(json!([])),
        whole_answer(json!({"data": ["not-an-object"]})),
    ] {
        let (kind, text) = error(answer);
        assert_eq!(kind, ErrorKind::IntegrationInvalidResponse);
        assert!(text.contains("response was invalid"));
    }
}

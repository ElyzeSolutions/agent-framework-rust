//! `packages/ollama/tests/ollama/test_ollama_embedding_client.py`

use agent_framework_core::Environment;
use agent_framework_core::embedding::{EmbeddingClient, EmbeddingOptions, Embeddings, IntoInputs};
use agent_framework_core::telemetry::FreshProcess;
use agent_framework_core::types::{Content, ErrorKind, UsageDetails};
use agent_framework_ollama::OllamaEmbeddingClient;
use serde_json::{Value, json};

use crate::service::{Server, run};

fn client(server: &Server) -> OllamaEmbeddingClient {
    let builder = OllamaEmbeddingClient::builder().environment(Environment::empty());
    let builder = builder.model("nomic-embed-text").transport(server.clone());
    builder.build().unwrap()
}

fn get(server: &Server, inputs: impl IntoInputs, options: &EmbeddingOptions) -> Embeddings {
    run(client(server).embed(&inputs.into_inputs(), options)).unwrap()
}

fn numbers(embeddings: &Embeddings) -> Vec<Vec<f32>> {
    let items = embeddings.items.iter();
    items.map(|item| item.vector.to_f32().unwrap()).collect()
}

#[test]
fn test_ollama_embedding_construction() {
    let environment = Environment::empty().with("OLLAMA_EMBEDDING_MODEL", "nomic-embed-text");
    let client = OllamaEmbeddingClient::builder()
        .environment(environment)
        .build();
    assert_eq!(client.unwrap().model(), "nomic-embed-text");
}

#[test]
fn test_ollama_embedding_construction_with_params() {
    let builder = OllamaEmbeddingClient::builder().environment(Environment::empty());
    let builder = builder
        .model("nomic-embed-text")
        .host("http://localhost:11434");
    let client = builder.build().unwrap();
    assert_eq!(client.model(), "nomic-embed-text");
    assert_eq!(client.service_url(), "http://localhost:11434");
}

#[test]
fn test_ollama_embedding_construction_missing_model_raises() {
    let builder = OllamaEmbeddingClient::builder().environment(Environment::empty());
    let error = builder.build().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::SettingNotFound);
}

#[test]
fn test_ollama_embedding_get_embeddings() {
    let process = FreshProcess::start();
    let server = Server::whole(json!({
        "model": "nomic-embed-text",
        "embeddings": [[0.1, 0.2, 0.3], [0.4, 0.5, 0.6]],
        "prompt_eval_count": 10,
    }));
    let result = get(&server, ["hello", "world"], &EmbeddingOptions::new());
    assert_eq!(numbers(&result), [[0.1, 0.2, 0.3], [0.4, 0.5, 0.6]]);
    assert_eq!(result.items[0].model.as_deref(), Some("nomic-embed-text"));
    assert_eq!(
        result.usage,
        Some(UsageDetails::new().with(UsageDetails::INPUT, 10))
    );
    assert_eq!(server.request().path, "api/embed");
    assert_eq!(process.token().as_deref(), Some("v1.2000000000000000"));
    let expected = json!({"model": "nomic-embed-text", "input": ["hello", "world"]});
    assert_eq!(server.bodies(), [expected]);
}

#[test]
fn test_ollama_embedding_get_embeddings_empty_input() {
    let server = Server::default();
    let result = get(&server, Vec::<Content>::new(), &EmbeddingOptions::new());
    assert_eq!(result.items.len(), 0);
    assert_eq!(server.requests().len(), 0);
}

fn one() -> Server {
    Server::whole(json!({"model": "nomic-embed-text", "embeddings": [[0.1, 0.2]]}))
}

#[test]
fn test_ollama_embedding_get_embeddings_with_options() {
    let server = one();
    let options = EmbeddingOptions::new()
        .with("truncate", true)
        .dimensions(512);
    assert_eq!(get(&server, "hello", &options).items.len(), 1);
    let expected = json!({
        "model": "nomic-embed-text", "input": ["hello"], "truncate": true, "dimensions": 512,
    });
    assert_eq!(server.bodies(), [expected]);
}

#[test]
fn test_ollama_embedding_keep_alive_request() {
    let some = [
        json!(0),
        json!(0.0),
        json!(-1),
        json!(300),
        json!("0"),
        json!("5m"),
    ];
    for keep_alive in some.into_iter().chain([Value::Null]) {
        let server = one();
        let options = EmbeddingOptions::new().with("keep_alive", keep_alive.clone());
        assert_eq!(numbers(&get(&server, "hello", &options)), [[0.1, 0.2]]);
        let body = server.bodies().remove(0);
        let expected = Some(&keep_alive).filter(|value| !value.is_null());
        assert_eq!(body.get("keep_alive"), expected);
    }
}

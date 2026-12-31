use std::sync::{Arc, Mutex};

use agent_framework_core::embedding::EmbeddingOptions;
use agent_framework_core::types::ErrorKind;
use serde_json::json;

use crate::service::{Service, builder, client_of, embed, embed_with};

#[tokio::test]
async fn test_raw_client_sends_nvidia_options_without_telemetry() {
    let service = Service::one();
    let builder = builder().model("test-model").transport(service.clone());
    let client = builder.build().unwrap();
    let options = EmbeddingOptions::new().with("input_type", "query");
    embed_with(&client, "hello", options).await.unwrap();
    assert_eq!(service.bodies()[0]["input_type"], "query");
}

#[tokio::test]
async fn test_get_embeddings_returns_vectors() {
    let service = Service::one();
    let result = embed(&client_of(&service), "hello").await.unwrap();
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].vector.to_f32(), Some(vec![0.1, 0.2, 0.3]));
    assert_eq!(service.bodies()[0]["input"], json!(["hello"]));
}

#[tokio::test]
async fn test_requests_go_to_the_nvidia_host() {
    let service = Service::one();
    let own = service.clone();
    let opened = Arc::new(Mutex::new(String::new()));
    let seen = Arc::clone(&opened);
    let builder = builder().model("test-model").api_key("test-key");
    let client = builder.connect_with(move |address| {
        address.clone_into(&mut seen.lock().unwrap());
        Ok(own)
    });
    embed(&client.build().unwrap(), "hello").await.unwrap();
    assert_eq!(
        *opened.lock().unwrap(),
        "https://integrate.api.nvidia.com/v1/"
    );
    let request = service.requests().remove(0);
    assert_eq!(request.path, "embeddings");
    assert_eq!(request.headers["authorization"], "Bearer test-key");
}

#[tokio::test]
async fn test_input_type_and_truncate_reach_the_wire() {
    let service = Service::one();
    let options = EmbeddingOptions::new().with("input_type", "passage");
    let options = options.with("truncate", "END");
    embed_with(&client_of(&service), "hello", options)
        .await
        .unwrap();
    assert_eq!(service.bodies()[0]["input_type"], "passage");
    assert_eq!(service.bodies()[0]["truncate"], "END");
}

#[tokio::test]
async fn test_omitted_options_send_no_nvidia_fields() {
    let service = Service::one();
    embed(&client_of(&service), "hello").await.unwrap();
    let sent = &service.bodies()[0];
    assert_eq!(sent.get("input_type"), None);
    assert_eq!(sent.get("truncate"), None);
}

#[tokio::test]
async fn test_invalid_options_fail_before_the_request() {
    for (name, value) in [("input_type", "document"), ("truncate", "end")] {
        let service = Service::one();
        let options = EmbeddingOptions::new().with(name, value);
        let error = embed_with(&client_of(&service), "hello", options).await;
        let error = error.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
        assert!(error.message().contains(name));
        assert!(service.requests().is_empty());
    }
}

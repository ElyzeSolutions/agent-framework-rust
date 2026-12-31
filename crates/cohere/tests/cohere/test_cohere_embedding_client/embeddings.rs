use agent_framework_cohere::ServiceError;
use agent_framework_core::embedding::EmbeddingOptions;
use agent_framework_core::telemetry::FreshProcess;
use agent_framework_core::types::JsonMap;
use agent_framework_core::types::{Content, ErrorKind, UsageDetails};
use serde_json::json;

use crate::service::{PNG, Service, client_of, embed, embed_with, image, in_time, vectors_of};

fn input_tokens(count: i64) -> UsageDetails {
    UsageDetails::new().with(UsageDetails::INPUT, count)
}

#[tokio::test]
async fn test_text_image_and_combined_inputs() {
    use base64::Engine as _;

    let service = Service::good();
    let client = client_of(&service);
    let inputs = [
        vec![Content::text("plain text")],
        vec![Content::text("text content")],
        vec![image()],
        vec![Content::text("caption"), image()],
    ];
    let options = EmbeddingOptions::new();
    let process = FreshProcess::start();
    let result = in_time(client.embed_combined(&inputs, &options)).await;
    let result = result.unwrap();
    assert_eq!(process.token(), Some(format!("v1.{:x}", 1_u128 << 90)));
    assert_eq!(result.len(), 4);
    assert_eq!(result[1].vector.to_f32(), Some(vec![1.0, 0.2]));
    assert_eq!(result[0].dimensions(), Some(2));
    assert_eq!(result[0].model.as_deref(), Some("embed-v4.0"));
    assert_eq!(result.usage, Some(input_tokens(8)));

    assert_eq!(service.requests()[0].path, "v2/embed");
    let body = service.bodies().remove(0);
    assert_eq!(body["model"], "embed-v4.0");
    assert_eq!(body["input_type"], "search_document");
    assert_eq!(body["embedding_types"], json!(["float"]));
    let data = base64::engine::general_purpose::STANDARD.encode(PNG);
    let url = format!("data:image/png;base64,{data}");
    let image_part = json!({"type": "image_url", "image_url": {"url": url}});
    let expected = json!([
        {"content": [{"type": "text", "text": "plain text"}]},
        {"content": [{"type": "text", "text": "text content"}]},
        {"content": [image_part]},
        {"content": [{"type": "text", "text": "caption"}, image_part]},
    ]);
    assert_eq!(body["inputs"], expected);

    // A list of contents gives one vector for each of them.
    let single = embed(&client, vec![Content::text("plain text"), image()]).await;
    assert_eq!(single.unwrap().len(), 2);
    assert_eq!(service.bodies()[1]["inputs"][1], expected[2]);
}

#[tokio::test]
async fn test_large_input_is_split_into_batches() {
    let service = Service::good();
    let texts: Vec<_> = (0..97).map(|index| format!("text {index}")).collect();
    let result = embed(&client_of(&service), texts).await.unwrap();
    let bodies = service.bodies();
    let sizes: Vec<_> = bodies
        .iter()
        .map(|it| it["inputs"].as_array().unwrap().len())
        .collect();
    assert_eq!(sizes, [96, 1]);
    assert_eq!(result.len(), 97);
    assert_eq!(result[95].vector.to_f32(), Some(vec![95.0, 0.2]));
    assert_eq!(result[96].vector.to_f32(), Some(vec![0.0, 0.2]));
    assert_eq!(result.usage, Some(input_tokens(16)));
}

#[tokio::test]
async fn test_older_model_image_limit_is_reported_by_service() {
    let text = "total number of images must be at most 1";
    let service = Service::with(400, json!({"message": text}));
    let options = EmbeddingOptions::new().with("input_type", "image");
    let error = embed_with(&client_of(&service), vec![image(), image()], options).await;
    let error = error.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::IntegrationInvalidRequest);
    assert!(error.message().contains(text));
    let bodies = service.bodies();
    assert_eq!(bodies.len(), 1);
    assert_eq!(bodies[0]["input_type"], "image");
    assert_eq!(bodies[0]["inputs"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn test_remote_image_url_raises() {
    let service = Service::good();
    let remote = Content::uri("https://example.com/cat.jpg", Some("image/jpeg")).unwrap();
    let error = embed(&client_of(&service), remote).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.message().contains("base64 data URI"));
    assert!(service.requests().is_empty());
}

#[tokio::test]
async fn test_options_are_mapped() {
    let service = Service::good();
    let options = EmbeddingOptions::new()
        .model("embed-other")
        .dimensions(256)
        .with("input_type", "search_query")
        .with("truncate", "END")
        .with("max_tokens", 128);
    embed_with(&client_of(&service), "query", options)
        .await
        .unwrap();
    let body = service.bodies().remove(0);
    assert_eq!(body["model"], "embed-other");
    assert_eq!(body["input_type"], "search_query");
    assert_eq!(body["output_dimension"], 256);
    assert_eq!(body["truncate"], "END");
    assert_eq!(body["max_tokens"], 128);
}

#[tokio::test]
async fn test_empty_values_skip_request() {
    let service = Service::good();
    let result = embed(&client_of(&service), Vec::<String>::new()).await;
    assert!(result.unwrap().is_empty());
    assert!(service.requests().is_empty());
}

#[tokio::test]
async fn test_unsupported_inputs_raise_before_request() {
    for parts in [
        vec![Content::data(b"%PDF", "application/pdf")],
        vec![Content::uri("https://example.com/doc.pdf", Some("application/pdf")).unwrap()],
        vec![],
        vec![Content::function_call("c", "f", JsonMap::new())],
    ] {
        let service = Service::good();
        let client = client_of(&service);
        let options = EmbeddingOptions::new();
        let error = in_time(client.embed_combined(&[parts], &options)).await;
        let error = error.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
        assert!(error.message().contains("index 0"));
        assert!(service.requests().is_empty());
    }
}

#[tokio::test]
async fn test_count_mismatch_raises() {
    let service = Service::with(200, vectors_of(&json!([[0.1]])));
    let error = embed(&client_of(&service), ["a", "b"]).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
    let text = "1 float embeddings for 2 inputs";
    assert!(error.message().contains(text), "{error}");
}

#[tokio::test]
async fn test_api_errors_are_mapped() {
    for (status, kind) in [
        (401, ErrorKind::IntegrationInvalidAuth),
        (403, ErrorKind::IntegrationInvalidAuth),
        (400, ErrorKind::IntegrationInvalidRequest),
        (500, ErrorKind::Integration),
    ] {
        let service = Service::with(status, json!({"message": "failed"}));
        let error = embed(&client_of(&service), "a").await.unwrap_err();
        assert_eq!(error.kind(), kind);
        assert!(error.message().contains(&format!("status {status}")));
        let cause = error.downcast_ref::<ServiceError>().unwrap();
        assert_eq!(cause.message.as_deref(), Some("failed"));
    }
}

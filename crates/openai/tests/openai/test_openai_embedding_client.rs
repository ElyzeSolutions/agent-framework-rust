//! `packages/openai/tests/openai/test_openai_embedding_client.py`. The tests of Python that call the real service are not here.

use std::error::Error as _;

use agent_framework_core::Secret;
use agent_framework_core::embedding::{EmbeddingClient, EmbeddingOptions};
use agent_framework_core::telemetry::FreshProcess;
use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result, UsageDetails};
use agent_framework_openai::client::{Environment, token_from};
use agent_framework_openai::embeddings::{
    EmbeddingDialect, OpenAiEmbeddingClient, OpenAiEmbeddingClientBuilder,
};
use agent_framework_transport::TransportRequest;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};

use crate::embeddings::{
    MODEL, answer, body_of, builder, client_of, embed, encoded, numbers, read, service,
};
use crate::requests::map;

/// The variables of the tests of Python.
fn environment() -> Environment {
    Environment::empty()
        .with("OPENAI_API_KEY", "test-dummy-key")
        .with("OPENAI_MODEL", "test_model")
        .with("OPENAI_EMBEDDING_MODEL", "test_embedding_model")
}

fn from(environment: Environment) -> OpenAiEmbeddingClientBuilder {
    OpenAiEmbeddingClient::builder().environment(environment)
}

/// What arrives at the service, with all headers of the client.
fn sent(builder: OpenAiEmbeddingClientBuilder) -> TransportRequest {
    let service = service(&answer(&[json!([0.1])]));
    let seen = service.clone();
    let client = builder.connect_with(|_| Ok(service)).build().unwrap();
    embed(&client, &["test"], &EmbeddingOptions::new()).unwrap();
    seen.request()
}

#[test]
fn test_openai_construction_with_explicit_params() {
    let client = builder().model(MODEL).api_key("test-key").build().unwrap();
    assert_eq!(client.model(), Some(MODEL));
    let client: &dyn EmbeddingClient = &client;
    let info = client.info();
    assert_eq!(info.provider.as_deref(), Some("openai"));
    assert_eq!(info.default_model.as_deref(), Some(MODEL));
}

#[test]
fn test_public_openai_embedding_client_accepts_secret_string() {
    let builder = builder().model(MODEL).api_key(Secret::new("test-key"));
    let request = sent(builder);
    assert_eq!(request.headers["authorization"], "Bearer test-key");
}

#[test]
fn test_openai_construction_from_env() {
    let client = from(environment()).build().unwrap();
    assert_eq!(client.model(), Some("test_embedding_model"));
}

#[test]
fn test_with_callable_api_key() {
    let key = token_from(async || Ok("test-api-key-123".to_owned()));
    let request = sent(builder().model(MODEL).api_key_provider(key));
    assert_eq!(request.headers["authorization"], "Bearer test-api-key-123");
    assert_eq!(request.path, "embeddings");
}

#[test]
fn test_openai_construction_without_openai_or_azure_config_raises_clear_error() {
    let error = builder().model(MODEL).build().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::SettingNotFound);
}

#[test]
fn test_openai_construction_falls_back_to_openai_model() {
    let environment = Environment::empty()
        .with("OPENAI_API_KEY", "test-dummy-key")
        .with("OPENAI_MODEL", "test_model");
    let client = from(environment).build().unwrap();
    assert_eq!(client.model(), Some("test_model"));
}

#[test]
fn test_openai_get_embeddings() {
    let service = service(&answer(&[json!([0.1, 0.2, 0.3]), json!([0.4, 0.5, 0.6])]));
    let options = EmbeddingOptions::new();
    let result = embed(&client_of(&service), &["hello", "world"], &options).unwrap();
    assert_eq!(numbers(&result), [[0.1, 0.2, 0.3], [0.4, 0.5, 0.6]]);
    assert_eq!(result[0].model.as_deref(), Some(MODEL));
    assert_eq!(result[0].dimensions(), Some(3));
    assert_eq!(service.body()["input"], json!(["hello", "world"]));
}

#[test]
fn test_openai_get_embeddings_honors_response_indexes() {
    let mut body = answer(&[json!([0.1, 0.2]), json!([0.3, 0.4])]);
    body["data"].as_array_mut().unwrap().reverse();
    assert_eq!(numbers(&read(&body, 2).unwrap()), [[0.1, 0.2], [0.3, 0.4]]);
}

#[test]
fn test_openai_get_embeddings_usage() {
    let mut body = answer(&[json!([0.1])]);
    body["usage"] = json!({"prompt_tokens": 10, "total_tokens": 10});
    let usage = read(&body, 1).unwrap().usage.unwrap();
    assert_eq!(usage.get(UsageDetails::INPUT), Some(10));
    assert_eq!(usage.get(UsageDetails::TOTAL), Some(10));
}

#[test]
fn test_openai_options_passthrough_dimensions() {
    let service = service(&answer(&[json!([0.1])]));
    let options = EmbeddingOptions::new().dimensions(256);
    let result = embed(&client_of(&service), &["test"], &options).unwrap();
    assert_eq!(service.body()["dimensions"], 256);
    assert_eq!(result.options, Some(options));
}

#[test]
fn test_openai_options_passthrough_encoding_format() {
    for format in ["base64", "float"] {
        let body = body_of(&EmbeddingOptions::new().with("encoding_format", format));
        assert_eq!(body["encoding_format"], format);
    }
}

/// The package of `OpenAI` for Python adds `encoding_format` to each request, so the client does it too.
#[test]
fn test_openai_does_not_forward_unknown_options() {
    let body = body_of(&EmbeddingOptions::new().with("input_type", "query"));
    let expected = json!({"input": ["test"], "model": MODEL, "encoding_format": "base64"});
    assert_eq!(body, expected);
}

/// A service with one more option.
struct Compatible;

impl EmbeddingDialect for Compatible {
    fn fields(&self, options: &EmbeddingOptions, fields: &mut JsonMap) -> Result<()> {
        match options.additional_properties.get("input_type") {
            Some(Value::String(kind)) if kind == "query" => {
                fields.insert("input_type".to_owned(), "query".into());
                Ok(())
            }
            _ => Err(Error::new(ErrorKind::InvalidValue, "unsupported option")),
        }
    }
}

#[test]
fn test_subclass_extra_request_options_are_forwarded() {
    let service = service(&answer(&[json!([0.1])]));
    let builder = builder().model(MODEL).transport(service.clone());
    let client = builder.dialect(Compatible).build().unwrap();
    let options = EmbeddingOptions::new().dimensions(8);
    embed(&client, &["test"], &options.with("input_type", "query")).unwrap();
    let body = map(service.body());
    assert_eq!(body["input_type"], "query");
    assert_eq!(body["dimensions"], 8);
}

#[test]
fn test_rejected_extra_request_options_send_nothing() {
    let service = service(&answer(&[json!([0.1])]));
    let builder = builder().model(MODEL).transport(service.clone());
    let client = builder.dialect(Compatible).build().unwrap();
    let process = FreshProcess::start();
    let error = embed(&client, &["test"], &EmbeddingOptions::new()).unwrap_err();
    assert_eq!(process.token(), None);
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert_eq!(error.message(), "unsupported option");
    assert!(service.requests().is_empty());
}

#[test]
fn test_embedding_request_marks_openai_feature() {
    let process = FreshProcess::start();
    let client = client_of(&service(&answer(&[json!([0.1])])));
    assert_eq!(process.token(), None);
    embed(&client, &["test"], &EmbeddingOptions::new()).unwrap();
    assert_eq!(process.token(), Some(format!("v1.{:x}", 1_u128 << 56)));
}

fn as_base64() -> EmbeddingOptions {
    EmbeddingOptions::new().with("encoding_format", "base64")
}

#[test]
fn test_openai_base64_decoding() {
    let service = service(&answer(&[encoded(&[0.1, 0.2, 0.3]).into()]));
    let result = embed(&client_of(&service), &["test"], &as_base64()).unwrap();
    assert_eq!(numbers(&result), [[0.1, 0.2, 0.3]]);
    assert_eq!(result[0].dimensions(), Some(3));
}

#[test]
fn test_openai_base64_misaligned_payload_raises_descriptive_error() {
    let mut bytes = 0.5_f32.to_le_bytes().to_vec();
    bytes.push(0);
    let mut body = answer(&[encoded(&[0.25]).into(), STANDARD.encode(bytes).into()]);
    // The message has the number of the text, not the place in the list.
    body["data"].as_array_mut().unwrap().reverse();
    let client = client_of(&service(&body));
    let error = embed(&client, &["first", "second"], &as_base64()).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
    for part in [
        "input index 1",
        "decoded to 5 bytes",
        "cannot be split into 4-byte little-endian floats",
    ] {
        assert!(error.message().contains(part), "{error}");
    }
}

#[test]
fn test_openai_base64_decoding_rejects_undecodable_payload() {
    for payload in ["!!!not-base64!!!", "é"] {
        let mut body = answer(&[payload.into()]);
        body["data"][0]["index"] = 1.into();
        let client = client_of(&service(&body));
        let error = embed(&client, &["test"], &as_base64()).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
        assert!(error.message().contains("input index 1"), "{error}");
        assert!(error.source().is_some());
    }
}

/// Only a client with a transport of the program can be without a model.
#[test]
fn test_openai_error_when_no_model() {
    let service = service(&answer(&[json!([0.1])]));
    let client = builder().transport(service.clone()).build().unwrap();
    let error = embed(&client, &["test"], &EmbeddingOptions::new()).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert_eq!(error.message(), "model is required");
    assert!(service.requests().is_empty());
}

#[test]
fn test_openai_empty_values_returns_empty() {
    let service = service(&answer(&[]));
    let result = embed(&client_of(&service), &[], &EmbeddingOptions::new()).unwrap();
    assert!(result.is_empty());
    assert_eq!(result.usage, None);
    assert!(service.requests().is_empty());
}

//! The Embeddings API: what no test of Python has.

use agent_framework_core::embedding::{
    EmbeddingClient as _, EmbeddingClientExt as _, EmbeddingOptions,
};
use agent_framework_core::types::{Content, Error, ErrorKind};
use agent_framework_openai::embeddings::EmbeddingDialect;
use agent_framework_openai::response::ServiceError;
use http::StatusCode;
use serde_json::{Value, json};

use crate::embeddings::{
    MODEL, answer, body_of, builder, client_of, embed, encoded, numbers, read, service,
};
use crate::requests::{Service, run};

fn options() -> EmbeddingOptions {
    EmbeddingOptions::new()
}

/// The error for a refusal with this status.
fn refused(status: u16) -> Error {
    let body = json!({"error": {"message": "no", "code": "a_code"}});
    let service = Service::with(StatusCode::from_u16(status).unwrap(), &body);
    embed(&client_of(&service), &["a"], &options()).unwrap_err()
}

/// A program with a store sees the same kinds from each embedding client.
#[test]
fn a_refusal_has_the_kind_of_an_embedding_client() {
    for (status, kind) in [
        (400, ErrorKind::IntegrationInvalidRequest),
        (401, ErrorKind::IntegrationInvalidAuth),
        (403, ErrorKind::IntegrationInvalidAuth),
        (404, ErrorKind::IntegrationInvalidRequest),
        (429, ErrorKind::Integration),
        (500, ErrorKind::Integration),
    ] {
        let error = refused(status);
        assert_eq!(error.kind(), kind, "{status}");
        let cause = error.downcast_ref::<ServiceError>().unwrap();
        assert_eq!(cause.status.unwrap().as_u16(), status);
        assert_eq!(cause.code.as_deref(), Some("a_code"));
        let text = "The service failed to make the embeddings: ";
        assert!(error.message().starts_with(text), "{error}");
    }
}

#[test]
fn a_wrong_option_of_the_call_is_a_mistake_of_the_request() {
    let service = service(&answer(&[json!([1.0])]));
    let options = options().with("timeout", "soon");
    let error = embed(&client_of(&service), &["a"], &options).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::IntegrationInvalidRequest);
    assert!(service.requests().is_empty());
}

/// Options about the call do not go into the body.
#[test]
fn a_call_can_have_its_own_headers_and_query() {
    let service = service(&answer(&[json!([1.0])]));
    let options = options()
        .with("extra_headers", json!({"x-team": "search"}))
        .with("extra_query", json!({"trace": true}))
        .with("timeout", 5);
    embed(&client_of(&service), &["a"], &options).unwrap();
    let request = service.request();
    assert_eq!(request.headers["x-team"], "search");
    assert_eq!(request.headers["accept"], "application/json");
    assert_eq!(request.path, "embeddings?trace=true");
    assert_eq!(request.call.idle_timeout.unwrap().as_secs(), 5);
    let names: Vec<_> = service
        .body()
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect();
    assert_eq!(names.len(), 3, "{names:?}");
}

#[test]
fn options_without_a_value_are_not_sent() {
    let options = options()
        .with("user", Value::Null)
        .with("encoding_format", "");
    let expected = json!({"input": ["test"], "model": MODEL, "encoding_format": "base64"});
    assert_eq!(body_of(&options), expected);
    let body = body_of(&options.with("user", "u-1").model("other"));
    assert_eq!(body["user"], "u-1");
    assert_eq!(body["model"], "other");
}

#[test]
fn a_request_that_no_service_can_do_is_not_sent() {
    let service = service(&answer(&[json!([1.0])]));
    let client = client_of(&service);
    let error = embed(&client, &["a"], &options().dimensions(0)).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    let image = Content::uri("https://x.test/a.png", Some("image/png")).unwrap();
    let inputs = [Content::text("a"), image];
    let error = run(client.embed(&inputs, &options())).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.message().contains("index 1 is 'uri'"), "{error}");
    assert!(service.requests().is_empty());
}

/// The service decides about the form. The client reads both, whatever it asked for.
#[test]
fn both_forms_give_the_same_vector() {
    let own = [0.1, -2.5e-7, 3.0];
    let body = answer(&[json!([0.1, -2.5e-7, 3]), encoded(&own).into()]);
    assert_eq!(numbers(&read(&body, 2).unwrap()), [own, own]);
}

/// Some services leave a number out when it is 0.
#[test]
fn vectors_without_a_number_have_the_order_of_the_texts() {
    let mut body = answer(&[json!([1.0]), json!([2.0])]);
    for item in body["data"].as_array_mut().unwrap() {
        item.as_object_mut().unwrap().remove("index");
    }
    assert_eq!(numbers(&read(&body, 2).unwrap()), [[1.0], [2.0]]);
}

/// A vector at the wrong place would belong to another text, and nobody would see it.
#[test]
fn an_answer_that_misses_a_vector_is_an_error() {
    let body = answer(&[json!([1.0]), json!([2.0])]);
    let mut twice = body.clone();
    twice["data"][1]["index"] = 0.into();
    for (body, texts) in [(&body, 3), (&body, 1), (&twice, 2)] {
        let error = read(body, texts).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
        assert!(error.message().contains("2 vectors for"), "{error}");
    }
}

#[test]
fn a_body_that_is_no_answer_is_an_error() {
    for body in [
        json!({"object": "list"}),
        json!([1]),
        answer(&[Value::Null]),
        answer(&[json!(["a"])]),
        answer(&[json!([1e300])]),
    ] {
        let error = read(&body, 1).unwrap_err();
        assert_eq!(
            error.kind(),
            ErrorKind::IntegrationInvalidResponse,
            "{body}"
        );
    }
}

#[test]
fn an_error_with_a_status_of_success_is_an_error() {
    let error = read(&json!({"error": {"message": "too busy"}}), 1).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Integration);
    assert!(error.message().contains("too busy"), "{error}");
}

#[test]
fn odd_fields_do_not_stop_an_answer() {
    let mut body = answer(&[json!([1.0])]);
    body["model"] = 5.into();
    body["usage"] = json!({"prompt_tokens": "many"});
    let result = read(&body, 1).unwrap();
    // The model of the request.
    assert_eq!(result[0].model.as_deref(), Some(MODEL));
    assert_eq!(result.usage, None);
}

struct Local;

impl EmbeddingDialect for Local {
    fn explain(&self, error: Error) -> Error {
        Error::new(error.kind(), "Is the server started?").with_source(error)
    }
}

/// The address and the key of `OpenAI` never go to another service.
#[test]
fn another_service_needs_no_key() {
    let service = service(&answer(&[json!([1.0])]));
    let seen = service.clone();
    let client = builder()
        .other_service("local", "http://localhost:8080/v1")
        .model("small")
        .connect_with(|_| Ok(service))
        .build()
        .unwrap();
    let vector = run(client.embed_vector("a", &options())).unwrap();
    assert_eq!(vector.to_f32().unwrap(), [1.0]);
    let request = seen.request();
    assert_eq!(request.path, "embeddings");
    assert!(!request.headers.contains_key("authorization"));
    let info = client.info();
    assert_eq!(info.provider.as_deref(), Some("local"));
    assert_eq!(info.url.as_deref(), Some("http://localhost:8080/v1/"));
    assert_eq!(info.default_model.as_deref(), Some("small"));
}

#[test]
fn another_service_can_change_an_error() {
    let service = Service::with(StatusCode::BAD_GATEWAY, &Value::Null);
    let builder = builder().model("small").transport(service).dialect(Local);
    let error = embed(&builder.build().unwrap(), &["a"], &options()).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Integration);
    assert_eq!(error.message(), "Is the server started?");
}

#[test]
fn a_vector_has_only_real_numbers() {
    for number in [f32::NAN, f32::INFINITY] {
        let body = answer(&[json!(encoded(&[1.0])), json!(encoded(&[1.0, number]))]);
        let error = read(&body, 2).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
    }
}

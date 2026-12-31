//! Rules that the tests of Microsoft do not have.
#![cfg(test)]

use agent_framework_core::Environment;
use agent_framework_core::embedding::EmbeddingOptions;
use agent_framework_core::types::{Content, ErrorKind};
use agent_framework_nvidia::ServiceError;
use http::{HeaderMap, HeaderValue};
use serde_json::{Value, json};
use service::{Service, builder, client_of, embed, embed_with, payload, texts};

#[path = "../common/service.rs"]
#[expect(
    dead_code,
    reason = "some helpers are only for the tests of the Python package"
)]
mod service;

#[test]
fn no_text_about_a_client_shows_a_secret() {
    let header = HeaderValue::from_static("hidden-header");
    let headers = HeaderMap::from_iter([("x-key".parse().unwrap(), header)]);
    let url = "https://user:hidden-password@nim.test/?sig=hidden-query";
    let builder = || {
        let builder = builder().model("m").api_key("hidden-key");
        builder.headers(headers.clone()).base_url(url)
    };
    let client = builder().build().unwrap();
    for text in [
        format!("{:?}", builder()),
        format!("{client:?}"),
        format!("{:?}", client.settings()),
    ] {
        assert!(!text.contains("hidden"), "{text}");
    }
}

/// The service can send the vectors as bytes, and in another order.
#[tokio::test]
async fn vectors_come_as_bytes_and_in_any_order() {
    let mut body = payload(&[json!("AACAPwAAAEA="), json!([3, 4])], 2);
    body["data"].as_array_mut().unwrap().reverse();
    let service = Service::with(200, body);
    let options = EmbeddingOptions::new().with("encoding_format", "base64");
    let options = options.with("user", "u1").dimensions(2);
    let result = embed_with(&client_of(&service), texts(2), options).await;
    let result = result.unwrap();
    assert_eq!(result[0].vector.to_f32(), Some(vec![1.0, 2.0]));
    assert_eq!(result[1].vector.to_f32(), Some(vec![3.0, 4.0]));
    let sent = &service.bodies()[0];
    assert_eq!(sent["encoding_format"], "base64");
    assert_eq!(sent["user"], "u1");
    assert_eq!(sent["dimensions"], 2);
}

/// A vector at the wrong place would belong to another text, and nobody would see it.
#[tokio::test]
async fn an_answer_that_does_not_fit_the_texts_is_an_error() {
    let vector = json!([0.1]);
    let mut twice = payload(&[vector.clone(), vector.clone()], 2);
    twice["data"][1]["index"] = 0.into();
    for body in [
        Value::Null,
        json!({"data": []}),
        payload(std::slice::from_ref(&vector), 1),
        payload(&[vector.clone(), vector.clone(), vector.clone()], 1),
        twice,
        payload(&[vector.clone(), json!("AACA")], 1),
        payload(&[vector.clone(), json!("?")], 1),
        payload(&[vector, json!(["1"])], 1),
    ] {
        let service = Service::with(200, body);
        let error = embed(&client_of(&service), texts(2)).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
    }
}

#[tokio::test]
async fn a_refusal_says_whose_mistake_it_is() {
    for (status, kind, body) in [
        (
            401,
            ErrorKind::IntegrationInvalidAuth,
            json!({"detail": "why"}),
        ),
        (
            403,
            ErrorKind::IntegrationInvalidAuth,
            json!({"message": "why"}),
        ),
        (
            413,
            ErrorKind::IntegrationInvalidRequest,
            json!({"error": "why"}),
        ),
        (
            429,
            ErrorKind::Integration,
            json!({"error": {"message": "why"}}),
        ),
        (500, ErrorKind::Integration, json!({"message": "why"})),
    ] {
        let service = Service::with(status, body);
        let error = embed(&client_of(&service), "a").await.unwrap_err();
        assert_eq!(error.kind(), kind);
        assert!(error.message().contains("why"), "{error}");
        let cause = error.downcast_ref::<ServiceError>().unwrap();
        assert_eq!(cause.status.unwrap().as_u16(), status);
    }
}

/// An error in the last input must not cost the requests before it.
#[tokio::test]
async fn all_inputs_are_checked_before_the_first_request() {
    let service = Service::counting(None);
    let mut inputs = vec![Content::text("a"); 300];
    inputs.push(Content::data(b"x", "image/png"));
    let error = embed(&client_of(&service), inputs).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.message().contains("index 300"));
    assert!(service.requests().is_empty());
}

/// The size of a request counts, whatever letters are in the texts. The service refuses 2 MiB.
#[tokio::test]
async fn no_request_is_longer_than_the_service_takes() {
    for letter in ["\u{1}", "\"", "\n", "é", "𝄞", "\u{7f}", "a"] {
        let service = Service::counting(None);
        let texts = vec![letter.repeat(100_000 / letter.len()); 60];
        let result = embed(&client_of(&service), texts).await.unwrap();
        assert_eq!(result.len(), 60);
        assert!(service.requests().iter().all(|it| it.body.len() < 2 << 20));
    }
}

/// The client is built on the one of `OpenAI`. A key or an organization for that service must not go to this one.
#[tokio::test]
async fn no_variable_of_openai_goes_to_nvidia() {
    let environment = Environment::empty()
        .with("OPENAI_API_KEY", "other-key")
        .with("OPENAI_BASE_URL", "https://other.test/v1")
        .with("OPENAI_ORG_ID", "other-org")
        .with("OPENAI_PROJECT_ID", "other-project")
        .with("OPENAI_EMBEDDING_MODEL", "other-model")
        .with("AZURE_OPENAI_ENDPOINT", "https://other.test");
    let missing = builder().environment(environment.clone()).model("m");
    let error = missing.build().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::SettingNotFound);

    let service = Service::one();
    let own = service.clone();
    let client = builder().environment(environment).model("m").api_key("key");
    let client = client.connect_with(move |address| {
        assert_eq!(address, "https://integrate.api.nvidia.com/v1/");
        Ok(own)
    });
    embed(&client.build().unwrap(), "a").await.unwrap();
    let request = service.requests().remove(0);
    assert_eq!(request.headers["authorization"], "Bearer key");
    let mut values = request.headers.values();
    assert!(!values.any(|value| value.to_str().unwrap().contains("other")));
    assert_eq!(service.bodies()[0]["model"], "m");
}

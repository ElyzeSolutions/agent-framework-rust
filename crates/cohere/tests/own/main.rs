//! Rules that the tests of Microsoft do not have.
#![cfg(test)]

use agent_framework_cohere::{ServiceError, blocking_token, token_from};
use agent_framework_core::Environment;
use agent_framework_core::embedding::EmbeddingOptions;
use agent_framework_core::types::{Content, ErrorKind};
use http::{HeaderMap, HeaderValue};
use serde_json::{Value, json};
use service::{Service, answer, builder, client_of, embed, embed_with, foundry, vectors_of};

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
    let environment = Environment::empty().with("COHERE_API_KEY", "hidden-variable");
    let url = "https://user:hidden-password@cohere.test/?sig=hidden-query";
    let builder = || {
        let builder = builder().environment(environment.clone()).model("m");
        builder
            .api_key("hidden-key")
            .headers(headers.clone())
            .base_url(url)
    };
    for text in [
        format!("{:?}", builder()),
        format!("{:?}", builder().build().unwrap()),
    ] {
        assert!(!text.contains("hidden"), "{text}");
    }
}

/// The name of the resource is a part of the name of the host. With other letters the key would go to another server.
#[test]
fn a_resource_with_other_letters_is_refused() {
    for resource in ["example.com/", "a.b", "a@b", "a b"] {
        let error = foundry().resource(resource).api_key("k").build();
        assert_eq!(error.unwrap_err().kind(), ErrorKind::InvalidValue);
    }
}

#[tokio::test]
async fn a_token_that_is_missing_is_an_error() {
    let service = Service::good();
    let own = service.clone();
    let builder = foundry()
        .resource("r")
        .credential(token_from(|| async { Ok(String::new()) }));
    let client = builder.connect_with(|_| Ok(own)).build().unwrap();
    let error = embed(&client, "a").await.unwrap_err();
    assert!(error.message().contains("empty token"), "{error}");

    let own = service.clone();
    let builder = foundry()
        .resource("r")
        .credential(blocking_token(|| panic!("broken")));
    let client = builder.connect_with(|_| Ok(own)).build().unwrap();
    for _ in 0..2 {
        let error = embed(&client, "a").await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Integration);
    }
    assert!(service.requests().is_empty());
}

/// A key with a line break could add a header. The error does not show it.
#[tokio::test]
async fn a_key_that_no_header_can_have_is_an_error() {
    let service = Service::good();
    let own = service.clone();
    let builder = builder().model("m").api_key("hidden\nx-other: 1");
    let client = builder.connect_with(|_| Ok(own)).build().unwrap();
    let error = embed(&client, "a").await.unwrap_err();
    assert!(!format!("{error} {error:?}").contains("hidden"));
    assert!(service.requests().is_empty());
}

#[tokio::test]
async fn an_answer_that_is_no_list_of_vectors_is_an_error() {
    for body in [
        Value::Null,
        json!({}),
        json!({"embeddings": null}),
        json!({"embeddings": {"int8": [[1]]}}),
        vectors_of(&json!([["1"]])),
        vectors_of(&json!([[1e40]])),
        vectors_of(&json!([[-1e300]])),
        vectors_of(&json!([[0.1], [0.2]])),
    ] {
        let service = Service::with(200, body);
        let error = embed(&client_of(&service), "a").await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
    }
}

#[tokio::test]
async fn an_answer_without_a_cost_is_good() {
    for meta in [
        Value::Null,
        json!({}),
        json!({"billed_units": {"images": 1}}),
        json!({"billed_units": {"input_tokens": 1e300, "image_tokens": 1}}),
    ] {
        let body = json!({"embeddings": {"float": [[1]]}, "meta": meta});
        let result = embed(&client_of(&Service::with(200, body)), "a").await;
        assert_eq!(result.unwrap().usage, None);
    }
}

/// The same request can work later, so it has no mistake.
#[tokio::test]
async fn a_service_that_is_busy_is_no_mistake_of_the_program() {
    let service = Service::new(|_| {
        let mut busy = answer(429, &json!({"message": "slow down"}));
        busy.headers
            .insert("retry-after", HeaderValue::from_static("3"));
        busy
    });
    let error = embed(&client_of(&service), "a").await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Integration);
    let cause = error.downcast_ref::<ServiceError>().unwrap();
    assert_eq!(cause.retry_after().unwrap().as_secs(), 3);
}

/// An error in the last input must not cost the requests before it.
#[tokio::test]
async fn all_inputs_are_checked_before_the_first_request() {
    let service = Service::good();
    let mut inputs = vec![Content::text("a"); 200];
    inputs.push(Content::data(b"x", "audio/wav"));
    let error = embed(&client_of(&service), inputs).await.unwrap_err();
    assert!(error.message().contains("index 200"));
    let options = EmbeddingOptions::new().dimensions(0);
    assert!(
        embed_with(&client_of(&service), "a", options)
            .await
            .is_err()
    );
    assert!(service.requests().is_empty());
}

/// An option without a value is not sent.
#[tokio::test]
async fn an_empty_option_counts_as_none() {
    let service = Service::good();
    let options = EmbeddingOptions::new()
        .with("input_type", "")
        .with("truncate", Value::Null);
    embed_with(&client_of(&service), "a", options)
        .await
        .unwrap();
    let body = service.bodies().remove(0);
    assert_eq!(body["input_type"], "search_document");
    assert!(body.get("truncate").is_none());
}

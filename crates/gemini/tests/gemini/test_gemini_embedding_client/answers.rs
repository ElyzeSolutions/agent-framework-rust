use agent_framework_core::embedding::EmbeddingOptions;
use agent_framework_core::types::ErrorKind;
use serde_json::{Value, json};

use super::{body, get, injected, query, vectors, vertex};
use crate::service::{Answer, Service};

/// The client refuses this answer to a request with some inputs.
fn assert_invalid(answer: Value, inputs: &[&str], options: &EmbeddingOptions, text: &str) {
    let service = Service::whole(answer);
    let error = get(&injected(&service), inputs.to_vec(), options).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
    assert!(error.message().contains(text), "{error}");
}

#[test]
fn test_missing_or_wrong_number_of_embeddings_rejected() {
    for answer in [
        json!({"embeddings": null}),
        vectors(json!([])),
        vectors(json!([[0.1]])),
        vectors(json!([[0.1], [0.2], [0.3]])),
    ] {
        assert_invalid(answer, &["one", "two"], &query(), "vectors for 2 inputs");
    }
}

#[test]
fn test_malformed_response_or_partial_enterprise_batch_rejected() {
    assert_invalid(Value::Null, &["one"], &query(), "invalid response");

    let service = Service::new([
        body(json!({"embedding": {"values": [0.1]}})),
        body(json!({})),
    ]);
    let error = get(&vertex(&service), ["one", "two"], &query()).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
    assert!(error.message().contains("vectors for 1 inputs"));
    assert_eq!(service.requests().len(), 2);
}

/// JSON has no `NaN` and no infinite number. A number that no `f32` can hold takes their place.
#[test]
fn test_invalid_vector_rejected() {
    for vector in [
        json!([]),
        json!([1e300]),
        json!(["not a number"]),
        json!([true]),
        json!(null),
    ] {
        assert_invalid(
            vectors(json!([vector])),
            &["text"],
            &query(),
            "invalid vector",
        );
    }
}

#[test]
fn test_invalid_token_count_rejected() {
    for count in [json!(-1), json!("many"), json!(true)] {
        let item = json!({"values": [0.1], "statistics": {"tokenCount": count}});
        let answer = json!({"embeddings": [item]});
        assert_invalid(answer, &["text"], &query(), "invalid token count");
    }
}

#[test]
fn test_dimension_mismatch_rejected() {
    let answer = vectors(json!([[0.1]]));
    assert_invalid(answer, &["text"], &query().dimensions(2), "requested 2");
}

#[test]
fn test_partial_or_fractional_statistics_do_not_report_incorrect_usage() {
    let counted = |count: Value| json!({"values": [0.1], "statistics": {"tokenCount": count}});
    for answer in [
        json!({"embeddings": [counted(json!(3.0)), counted(json!(1.5))]}),
        json!({"embeddings": [counted(json!(3.0)), {"values": [0.2]}]}),
        vectors(json!([[0.1], [0.2]])),
    ] {
        let service = Service::whole(answer);
        let result = get(&injected(&service), ["one", "two"], &query()).unwrap();
        assert_eq!(result.usage, None);
    }
}

#[test]
fn test_sdk_errors_are_translated() {
    let refused =
        |status, text: &str| Service::refusing(status, json!({"error": {"message": text}}));
    for (service, kind) in [
        (
            refused(401, "unauthorized"),
            ErrorKind::IntegrationInvalidAuth,
        ),
        (refused(403, "forbidden"), ErrorKind::IntegrationInvalidAuth),
        (
            refused(400, "bad request"),
            ErrorKind::IntegrationInvalidRequest,
        ),
        (
            refused(429, "rate limit"),
            ErrorKind::IntegrationInvalidRequest,
        ),
        (refused(500, "server error"), ErrorKind::Integration),
        (Service::new([Answer::Lost]), ErrorKind::Integration),
    ] {
        let error = get(&injected(&service), "text", &query()).unwrap_err();
        assert_eq!(error.kind(), kind);
        assert!(error.message().contains("Gemini embeddings"));
        assert!(std::error::Error::source(&error).is_some());
    }
}

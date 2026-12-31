//! What the answer adds to the span.

use agent_framework_core::ChatOptions;
use agent_framework_core::telemetry::names;
use agent_framework_core::types::{ChatResponse, FinishReason, Raw, UsageDetails};
use agent_framework_testkit::{Reply, SpanRecord};
use serde_json::json;

use super::{BASELINE, Probe, answer, client, said, test_model};

/// The span of a request with this answer.
async fn span(response: ChatResponse) -> SpanRecord {
    let probe = Probe::new(&[]);
    probe.span(client(response), test_model(), false).await
}

fn used(counts: &[(&'static str, i64)]) -> ChatResponse {
    let counts = counts.iter();
    let usage = counts.fold(UsageDetails::new(), |all, (name, count)| {
        all.with(*name, *count)
    });
    ChatResponse {
        usage_details: Some(usage),
        ..answer("Test")
    }
}

fn counts(span: &SpanRecord) -> [Option<String>; 5] {
    [
        names::INPUT_TOKENS,
        names::OUTPUT_TOKENS,
        names::CACHE_CREATION_TOKENS,
        names::CACHE_READ_TOKENS,
        names::REASONING_TOKENS,
    ]
    .map(|name| span.get(name))
}

/// The counts of [`counts`] as texts.
fn texts(counts: [Option<u32>; 5]) -> [Option<String>; 5] {
    counts.map(|count| count.map(|count| count.to_string()))
}

#[tokio::test]
async fn test_get_response_attributes_with_response_id() {
    let mut response = answer("Test");
    response.response_id = Some("resp_123".to_owned());
    let id = span(response).await.get(names::RESPONSE_ID);
    assert_eq!(id.as_deref(), Some("resp_123"));
}

#[tokio::test]
async fn test_get_response_attributes_with_finish_reason() {
    let mut response = answer("Test");
    response.finish_reason = Some(FinishReason::STOP);
    let reasons = span(response).await.json(names::FINISH_REASONS);
    assert_eq!(reasons, Some(json!(["stop"])));
}

#[tokio::test]
async fn test_get_response_attributes_finish_reason_from_raw() {
    let mut response = answer("Test");
    response.raw = Raw::new(json!({"finish_reason": "length"}));
    let reasons = span(response).await.json(names::FINISH_REASONS);
    assert_eq!(reasons, Some(json!(["length"])));
}

#[tokio::test]
async fn test_get_response_attributes_with_model() {
    let mut response = answer("Test");
    response.model = Some("gpt-4".to_owned());
    let model = span(response).await.get(names::RESPONSE_MODEL);
    assert_eq!(model.as_deref(), Some("gpt-4"));
}

#[tokio::test]
async fn test_get_response_attributes_with_usage() {
    let response = used(&[(UsageDetails::INPUT, 100), (UsageDetails::OUTPUT, 50)]);
    let expected = texts([Some(100), Some(50), None, None, None]);
    assert_eq!(counts(&span(response).await), expected);
}

const ALL: &[(&str, i64)] = &[
    (UsageDetails::INPUT, 0),
    (UsageDetails::OUTPUT, 50),
    (UsageDetails::CACHE_CREATION, 10),
    (UsageDetails::CACHE_READ, 0),
    (UsageDetails::REASONING, 30),
];

#[tokio::test]
async fn test_get_response_attributes_with_additional_usage() {
    let expected = texts([Some(0), Some(50), Some(10), Some(0), Some(30)]);
    assert_eq!(counts(&span(used(ALL)).await), expected);
}

#[tokio::test]
async fn test_get_response_attributes_omits_post_v1_36_usage_under_baseline_semconv() {
    let probe = Probe::new(BASELINE);
    let span = probe.span(client(used(ALL)), test_model(), false).await;
    let expected = texts([Some(0), Some(50), None, None, None]);
    assert_eq!(counts(&span), expected);
}

#[tokio::test]
async fn test_get_response_attributes_maps_legacy_usage_keys() {
    let response = used(&[
        ("anthropic.cache_creation_input_tokens", 12),
        ("openai.cached_input_tokens", 0),
        ("completion/reasoning_tokens", 34),
    ]);
    let expected = texts([None, None, Some(12), Some(0), Some(34)]);
    assert_eq!(counts(&span(response).await), expected);
}

#[tokio::test]
async fn test_get_response_attributes_maps_openai_cache_write_tokens() {
    let response = used(&[
        ("openai.cache_write_tokens", 1024),
        ("openai.cached_input_tokens", 512),
    ]);
    let expected = texts([None, None, Some(1024), Some(512), None]);
    assert_eq!(counts(&span(response).await), expected);
}

/// The name and the model of a request without a model, or with this one.
async fn filled(asked: Option<&str>, answered: Option<&str>) -> (String, String) {
    let probe = Probe::new(&[]);
    let options = ChatOptions {
        model: asked.map(str::to_owned),
        ..ChatOptions::default()
    };
    let mut response = answer("Test");
    response.model = answered.map(str::to_owned);
    let span = probe.span(client(response), options, false).await;
    let model = span.get(names::REQUEST_MODEL).unwrap();
    (span.name, model)
}

fn pair(name: &str, model: &str) -> (String, String) {
    (name.to_owned(), model.to_owned())
}

#[tokio::test]
async fn test_backfill_request_model_when_unknown() {
    let filled = filled(None, Some("gpt-4o-mini")).await;
    assert_eq!(filled, pair("chat gpt-4o-mini", "gpt-4o-mini"));
}

#[tokio::test]
async fn test_backfill_request_model_noop_when_request_model_known() {
    let filled = filled(Some("gpt-4o"), Some("gpt-4o-mini")).await;
    assert_eq!(filled, pair("chat gpt-4o", "gpt-4o"));
}

#[tokio::test]
async fn test_backfill_request_model_noop_when_response_model_missing() {
    let filled = filled(None, None).await;
    assert_eq!(filled, pair("chat unknown", "unknown"));
}

#[tokio::test]
async fn test_chat_client_backfills_request_model_from_response() {
    let probe = Probe::new(&[]);
    let mut response = answer("Test response");
    response.model = Some("resolved-model".to_owned());
    let options = ChatOptions::default();
    let span = probe.span(client(response), options, false).await;
    assert_eq!(span.name, "chat resolved-model");
    for name in [names::REQUEST_MODEL, names::RESPONSE_MODEL] {
        assert_eq!(span.get(name).as_deref(), Some("resolved-model"));
    }
    let metric = &agent_framework_core::telemetry::metrics::OPERATION_DURATION;
    let measured = probe.recording.measured(metric);
    let model = measured[0].get(names::REQUEST_MODEL);
    assert_eq!(model, Some("resolved-model"));
}

#[tokio::test]
async fn test_chat_client_streaming_backfills_request_model_from_response() {
    let probe = Probe::new(&[]);
    let mut response = answer("Hello world");
    response.model = Some("resolved-stream-model".to_owned());
    let reply = Reply::Both(vec![said("Hello"), said(" world")], response);
    let options = ChatOptions::default();
    let span = probe.span(client(reply), options, true).await;
    assert_eq!(span.name, "chat resolved-stream-model");
    for name in [names::REQUEST_MODEL, names::RESPONSE_MODEL] {
        assert_eq!(span.get(name).as_deref(), Some("resolved-stream-model"));
    }
}

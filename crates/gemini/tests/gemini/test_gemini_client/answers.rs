use agent_framework_core::ChatOptions;
use agent_framework_core::telemetry::FreshProcess;
use agent_framework_core::types::{ErrorKind, FinishReason, UsageDetails};
use agent_framework_transport::TransportErrorKind;
use serde_json::{Value, json};

use crate::service::{
    Answer, Service, answer, answer_to_hi, ask, client_of, hello, middle, read, send, stream_of,
    types, updates, with,
};

fn count(usage: Option<&UsageDetails>, name: &str) -> Option<i64> {
    usage.unwrap().get(name)
}

#[test]
fn test_get_response_returns_text() {
    let process = FreshProcess::start();
    let answer = answer_to_hi(answer(json!([{"text": "Hello!"}])));
    assert_eq!(answer.messages[0].text(), "Hello!");
    assert_eq!(process.token().as_deref(), Some("v1.800000000000000"));
}

fn refused(status: u16, message: &str) -> Service {
    Service::refusing(status, json!({"error": {"message": message}}))
}

#[test]
fn test_get_response_wraps_sdk_errors() {
    for (service, kind) in [
        (
            refused(401, "invalid api key"),
            ErrorKind::ChatClientInvalidAuth,
        ),
        (
            refused(403, "permission denied"),
            ErrorKind::ChatClientInvalidAuth,
        ),
        (
            refused(400, "bad request"),
            ErrorKind::ChatClientInvalidRequest,
        ),
        (refused(500, "server error"), ErrorKind::ChatClient),
        (Service::new([Answer::Lost]), ErrorKind::ChatClient),
    ] {
        let error = ask(&service, ChatOptions::default()).unwrap_err();
        assert_eq!(error.kind(), kind);
        assert!(error.message().contains("Gemini"));
    }
}

#[test]
fn test_get_response_streaming_wraps_sdk_errors() {
    let client = client_of(&refused(401, "invalid api key"));
    let (seen, end) = updates(&client, hello(ChatOptions::default()));
    assert_eq!(seen.len(), 0);
    assert_eq!(end.unwrap_err().kind(), ErrorKind::ChatClientInvalidAuth);

    let error = json!({"error": {"code": 403, "message": "permission denied", "status": "PERMISSION_DENIED"}});
    let client = client_of(&Service::stream([
        middle(json!([{"text": "partial"}])),
        error,
    ]));
    let (seen, end) = updates(&client, hello(ChatOptions::default()));
    assert_eq!(seen.len(), 1);
    let error = end.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ChatClientInvalidAuth);
    assert!(error.message().contains("Gemini") && error.message().contains("permission denied"));

    let events = vec![middle(json!([{"text": "partial"}]))];
    let broken = Answer::Events(events, Some(TransportErrorKind::Interrupted));
    let client = client_of(&Service::new([broken]));
    let error = send(&client, hello(ChatOptions::default())).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ChatClient);
}

/// An answer that does not name the version of its model.
fn nameless() -> Value {
    with(answer(json!([{"text": "Hi"}])), "modelVersion", Value::Null)
}

fn requested() -> ChatOptions {
    ChatOptions {
        model: Some("gemini-2.5-pro".into()),
        ..ChatOptions::default()
    }
}

#[test]
fn test_get_response_model_from_response() {
    let answer = with(nameless(), "modelVersion", "gemini-2.5-pro-002".into());
    assert_eq!(
        answer_to_hi(answer).model.as_deref(),
        Some("gemini-2.5-pro-002")
    );
}

#[test]
fn test_get_response_model_falls_back_to_configured_model() {
    assert_eq!(
        answer_to_hi(nameless()).model.as_deref(),
        Some("gemini-2.5-flash")
    );
}

#[test]
fn test_get_response_reports_requested_model_on_both_paths() {
    let whole = ask(&Service::whole(nameless()), requested()).unwrap();
    let streamed = client_of(&Service::stream([nameless()]));
    let streamed = send(&streamed, hello(requested())).unwrap();
    assert_eq!(whole.model.as_deref(), Some("gemini-2.5-pro"));
    assert_eq!(streamed.model.as_deref(), Some("gemini-2.5-pro"));
}

#[test]
fn test_get_response_streaming_model_from_chunk() {
    let event = with(nameless(), "modelVersion", "gemini-2.5-pro-002".into());
    let (updates, _) = stream_of([event]);
    assert_eq!(updates[0].model.as_deref(), Some("gemini-2.5-pro-002"));
}

#[test]
fn test_get_response_streaming_model_falls_back_to_configured_model() {
    let (updates, _) = stream_of([nameless()]);
    assert_eq!(updates[0].model.as_deref(), Some("gemini-2.5-flash"));
}

#[test]
fn test_get_response_streaming_model_falls_back_to_requested_model() {
    let client = client_of(&Service::stream([nameless()]));
    let (updates, _) = updates(&client, hello(requested()));
    assert_eq!(updates[0].model.as_deref(), Some("gemini-2.5-pro"));
}

#[test]
fn test_get_response_streaming_keeps_model_version_seen_earlier() {
    let first = with(
        middle(json!([{"text": "Hi"}])),
        "modelVersion",
        "gemini-2.5-pro-002".into(),
    );
    let client = client_of(&Service::stream([first, nameless()]));
    let (updates, end) = updates(&client, hello(requested()));
    let models: Vec<_> = updates
        .iter()
        .map(|update| update.model.as_deref().unwrap())
        .collect();
    assert_eq!(models, ["gemini-2.5-pro-002", "gemini-2.5-pro-002"]);
    assert_eq!(end.unwrap().model.as_deref(), Some("gemini-2.5-pro-002"));
}

#[test]
fn test_get_response_usage_details() {
    let usage = json!({"promptTokenCount": 20, "candidatesTokenCount": 8, "totalTokenCount": 28});
    let answer = answer_to_hi(with(nameless(), "usageMetadata", usage));
    let usage = answer.usage_details.as_ref();
    assert_eq!(count(usage, UsageDetails::INPUT), Some(20));
    assert_eq!(count(usage, UsageDetails::OUTPUT), Some(8));
    assert_eq!(count(usage, UsageDetails::TOTAL), Some(28));
}

#[test]
fn test_get_response_usage_details_includes_cached_and_reasoning_tokens() {
    let usage =
        json!({"promptTokenCount": 20, "cachedContentTokenCount": 12, "thoughtsTokenCount": 6});
    let answer = answer_to_hi(with(nameless(), "usageMetadata", usage));
    let usage = answer.usage_details.as_ref();
    assert_eq!(count(usage, UsageDetails::CACHE_READ), Some(12));
    assert_eq!(count(usage, UsageDetails::REASONING), Some(6));
}

#[test]
fn test_get_response_no_usage_when_metadata_absent() {
    let answer = answer_to_hi(with(nameless(), "usageMetadata", Value::Null));
    assert_eq!(answer.usage_details, None);
}

#[test]
fn test_finish_reason_mapping() {
    for (reason, expected) in [
        (Some("STOP"), Some("stop")),
        (Some("MAX_TOKENS"), Some("length")),
        (Some("SAFETY"), Some("content_filter")),
        (Some("RECITATION"), Some("content_filter")),
        (Some("LANGUAGE"), Some("content_filter")),
        (Some("BLOCKLIST"), Some("content_filter")),
        (Some("PROHIBITED_CONTENT"), Some("content_filter")),
        (Some("SPII"), Some("content_filter")),
        (Some("IMAGE_SAFETY"), Some("content_filter")),
        (Some("IMAGE_PROHIBITED_CONTENT"), Some("content_filter")),
        (Some("IMAGE_RECITATION"), Some("content_filter")),
        (Some("MALFORMED_FUNCTION_CALL"), Some("tool_calls")),
        (Some("UNEXPECTED_TOOL_CALL"), Some("tool_calls")),
        (Some("OTHER"), Some("OTHER")),
        (Some("TOO_MANY_TOOL_CALLS"), Some("TOO_MANY_TOOL_CALLS")),
        (Some("NO_IMAGE"), Some("NO_IMAGE")),
        (Some("IMAGE_OTHER"), Some("IMAGE_OTHER")),
        (None, None),
        (Some("FINISH_REASON_UNSPECIFIED"), None),
    ] {
        let mut candidate = json!({"content": {"parts": [{"text": "Hi"}]}});
        if let Some(reason) = reason {
            candidate = with(candidate, "finishReason", reason.into());
        }
        let answer = answer_to_hi(json!({"candidates": [candidate]}));
        let found = answer.finish_reason.as_ref().map(FinishReason::as_str);
        assert_eq!(found, expected, "{reason:?}");
    }
}

#[test]
fn test_thinking_parts_are_surfaced_as_reasoning() {
    let answer = answer_to_hi(answer(json!([
        {"text": "I should think first...", "thought": true},
        {"text": "The answer is 42."},
    ])));
    let contents = &answer.messages[0].contents;
    assert_eq!(types(contents), ["text_reasoning", "text"]);
    let reasoning = contents[0].as_reasoning().unwrap();
    assert_eq!(reasoning.text.as_deref(), Some("I should think first..."));
    assert_eq!(answer.messages[0].text(), "The answer is 42.");
}

#[test]
fn test_empty_thinking_part_produces_no_reasoning_content() {
    let contents = read(json!([{"thought": true}, {"text": "The answer is 42."}]));
    assert_eq!(types(&contents), ["text"]);
    assert_eq!(contents[0].as_text(), Some("The answer is 42."));
}

#[test]
fn test_executable_code_part_is_included_as_text() {
    let contents = read(json!([
        {"executableCode": {"language": "PYTHON", "code": "print(sum(range(10)))"}},
        {"codeExecutionResult": {"outcome": "OUTCOME_OK", "output": "45"}},
        {"text": "The sum of 0 through 9 is 45."},
    ]));
    let texts: Vec<_> = contents
        .iter()
        .filter_map(|content| content.as_text())
        .collect();
    assert_eq!(
        texts,
        [
            "print(sum(range(10)))",
            "45",
            "The sum of 0 through 9 is 45."
        ]
    );
}

#[test]
fn test_unknown_part_type_is_skipped() {
    let contents = read(json!([{"somethingNew": {"a": 1}}, {"text": "Hi"}]));
    assert_eq!(types(&contents), ["text"]);
}

#[test]
fn test_empty_executable_code_part_is_skipped() {
    let contents = read(json!([{"executableCode": {"code": ""}}, {"text": "Done."}]));
    assert_eq!(types(&contents), ["text"]);
    assert_eq!(contents[0].as_text(), Some("Done."));
}

#[test]
fn test_function_response_part_in_response_mapped_to_content() {
    let contents = read(json!([
        {"functionResponse": {"id": "call-99", "name": "f", "response": {"result": "done"}}},
    ]));
    let result = contents[0].as_function_result().unwrap();
    assert_eq!(
        (result.call_id.as_str(), result.text()),
        ("call-99", r#"{"result": "done"}"#)
    );
}

#[test]
fn test_empty_candidates_returns_empty_message() {
    for candidates in [Value::Null, json!([])] {
        let answer = answer_to_hi(with(nameless(), "candidates", candidates));
        assert_eq!(answer.messages[0].role, "assistant");
        assert_eq!(answer.messages[0].contents.len(), 0);
        assert_eq!(answer.finish_reason, None);
    }
}

#[test]
fn test_empty_candidates_in_stream_does_not_raise() {
    for candidates in [Value::Null, json!([])] {
        let (updates, _) = stream_of([with(middle(json!([])), "candidates", candidates)]);
        assert_eq!(updates.len(), 1);
        assert_eq!(updates[0].contents.len(), 0);
        assert_eq!(updates[0].finish_reason, None);
    }
}

#[test]
fn test_blocked_prompt_reports_content_filter() {
    let blocked = json!({
        "promptFeedback": {"blockReason": "SAFETY"},
        "usageMetadata": {"promptTokenCount": 8, "totalTokenCount": 8},
        "modelVersion": "gemini-2.5-flash",
    });
    for answer in [answer_to_hi(blocked.clone()), stream_of([blocked]).1] {
        assert_eq!(answer.text(), "");
        assert_eq!(answer.finish_reason, Some(FinishReason::CONTENT_FILTER));
        assert_eq!(
            count(answer.usage_details.as_ref(), UsageDetails::INPUT),
            Some(8)
        );
    }
}

/// The service cuts the answer after some text, and then blocks the request for the rest.
#[test]
fn test_blocked_continuation_hop_reports_content_filter() {
    let partial = json!({"candidates": [{
        "content": {"role": "model", "parts": [{"text": "partial answer"}]},
        "continuationToken": "next",
    }]});
    let blocked = json!({"promptFeedback": {"blockReason": "SAFETY"}});
    let body = |answer: &Value| Answer::Body(http::StatusCode::OK, answer.to_string());
    let whole = Service::new([body(&partial), body(&blocked)]);
    let events = |answer: Value| Answer::Events(vec![answer], None);
    let streamed = Service::new([events(partial), events(blocked)]);
    let answers = [
        ask(&whole, ChatOptions::default()),
        send(&client_of(&streamed), hello(ChatOptions::default())),
    ];
    for answer in answers {
        let answer = answer.unwrap();
        assert_eq!(answer.text(), "partial answer");
        assert_eq!(answer.finish_reason, Some(FinishReason::CONTENT_FILTER));
    }
    for service in [whole, streamed] {
        let bodies = service.bodies();
        assert_eq!(bodies.len(), 2);
        assert_eq!(bodies[1]["continuationToken"], "next");
        assert_eq!(bodies[1]["contents"], bodies[0]["contents"]);
    }
}

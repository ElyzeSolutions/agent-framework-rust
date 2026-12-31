//! Saved states with a strange form, and answers that failed only in a part.

use serde_json::{Value, json};

use crate::host::{Host, Plain};
use crate::state::{empty, finished, noon, read};
use crate::test_executors::one_call::{ask, response, typed};

#[tokio::test]
async fn test_sdk_coercible_nonobjects_are_rejected_before_cache_changes_or_writes() {
    for state in [
        json!([]),
        json!(""),
        json!([["schemaVersion", "1.1.0"], ["data", {"conversationHistory": []}]]),
    ] {
        let agent = Plain::say("must not run");
        let mut host = Host::new(agent.durable()).with_state(&state);
        let error = host
            .refuse(json!({"message": "question", "correlationId": "new"}))
            .await;
        assert!(error.message().contains("JSON object"), "{error}");
        host.call("reset", None).await.unwrap_err();
        assert_eq!(host.saved.as_deref(), Some(state.to_string().as_str()));
        assert_eq!(agent.requests.lock().unwrap().len(), 0);
    }
}

#[tokio::test]
async fn test_sdk_absent_state_and_real_empty_object_are_writable_v2() {
    for state in [None, Some(json!({}))] {
        let mut host = Host::new(Plain::say("x").durable());
        if let Some(state) = state {
            host = host.with_state(&state);
        }
        host.reset().await;
        assert_eq!(host.writes, 1);
        assert_eq!(host.raw(), empty("2.0.0"));
    }
}

/// An answer with an error of an old program, and this text after it.
fn old_failure(text: Option<&str>) -> Value {
    let mut contents = vec![
        json!({"type": "error", "error_code": "LegacyFailure", "message": "Legacy diagnostic"}),
    ];
    contents.extend(text.map(|text| json!({"type": "text", "text": text})));
    json!({
        "type": "agent_response",
        "messages": [{"role": "assistant", "contents": contents}],
        "additional_properties": {"provider": {"keep": [false, 0]}},
    })
}

#[tokio::test]
async fn test_real_dt_task_retains_legacy_typed_success_and_failure() {
    let played = ask(typed(), Ok(old_failure(Some("{\"answer\":42}")))).await;
    let answer = response(&played);
    let content = json!(answer.messages[0].contents[0]);
    assert_eq!(content["error_code"], "LegacyFailure");
    assert!(!answer.additional_properties.contains_key("durable_status"));
}

#[tokio::test]
async fn test_explicit_durable_status_still_skips_typed_validation() {
    for status in ["error", "already_completed", "accepted"] {
        let properties = json!({"durable_status": status, "correlation_id": "c"});
        let raw = json!({
            "type": "agent_response",
            "messages": [{"role": "assistant", "contents": [{"type": "text", "text": "not JSON"}]}],
            "value": {"answer": "not-an-integer"},
            "additional_properties": properties,
        });
        let played = ask(typed(), Ok(raw)).await;
        assert_eq!(
            played.output()["value"],
            json!({"answer": "not-an-integer"})
        );
        assert_eq!(json!(response(&played).additional_properties), properties);
    }
}

#[test]
fn test_dt_client_fills_only_missing_or_blank_failed_content_diagnostics() {
    let (code, text) = ("ProviderSpecific", "Provider diagnostic");
    for fields in [
        json!({}),
        json!({"errorCode": ""}),
        json!({"message": ""}),
        json!({"errorCode": "", "message": ""}),
        json!({"errorCode": code}),
        json!({"message": text}),
        json!({"errorCode": code, "message": ""}),
        json!({"errorCode": "", "message": text}),
        json!({"errorCode": "  ", "message": "  "}),
        json!({"errorCode": "  ProviderSpecific  ", "message": "  Provider diagnostic  "}),
    ] {
        let mut raw = finished("failed", false, false);
        let mut content = fields.clone();
        content["$type"] = "error".into();
        let partial = json!({"$type": "text", "text": "Partial answer"});
        raw["data"]["terminalResults"]["c"]["response"]["messages"][0]["contents"] =
            json!([partial, content]);
        let answer = read(&raw).response("c", noon()).unwrap().unwrap();
        let contents = json!(answer.messages[0].contents);
        assert_eq!(contents.as_array().unwrap().len(), 2);
        let or = |name: &str, other: &str| {
            let own = fields.get(name).and_then(Value::as_str);
            let own = own.filter(|text| !text.trim().is_empty());
            own.unwrap_or(other).to_owned()
        };
        assert_eq!(
            contents[1]["error_code"],
            or("errorCode", "provider_failure")
        );
        assert_eq!(contents[1]["message"], or("message", "Original failure."));
        assert_eq!(answer.additional_properties["durable_status"], "error");
        assert_eq!(answer.messages.len(), 1);
    }
}

#[tokio::test]
async fn test_legacy_content_does_not_suppress_required_response_format() {
    let played = ask(typed(), Ok(old_failure(Some("{\"answer\":42}")))).await;
    assert_eq!(played.output()["value"], json!({"answer": 42}));
    for text in [None, Some("not JSON")] {
        let played = ask(typed(), Ok(old_failure(text))).await;
        assert!(played.failure().contains("another form"), "{text:?}");
    }
    // An open question is no wrong answer here: the caller has to see it to answer it.
    let question = json!({
        "type": "function_approval_request", "id": "approval", "user_input_request": true,
        "function_call": {"type": "function_call", "call_id": "call", "name": "f", "arguments": "{}"},
    });
    let mut raw = old_failure(None);
    raw["messages"][0]["contents"] = json!([question]);
    let played = ask(typed(), Ok(raw)).await;
    assert_eq!(played.output()["value"], json!(null));
    assert_eq!(response(&played).user_input_requests().count(), 1);
}

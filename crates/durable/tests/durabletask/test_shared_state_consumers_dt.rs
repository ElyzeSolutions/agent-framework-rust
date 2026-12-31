//! What a caller gets from the saved answer of a turn, through the scheduler and inside an orchestration.

use std::time::Duration;

use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_durable::{DurableRunRequest, Polling};
use serde_json::{Value, json};

use crate::caller::{Counter, errors, offline};
use crate::state::{finished, noon, read, small_values};
use crate::test_executors::one_call::{ask, request, response, typed};
use crate::test_native_poll_boundary::{CORRELATION, good, payload, run, run_at, shared, text_of};

/// The code of the only error.
fn code(answer: &agent_framework_durable::RunAnswer) -> String {
    errors(&answer.response).remove(0).0
}

#[tokio::test(start_paused = true)]
async fn test_client_returns_canonical_result_and_metadata() {
    for outcome in ["succeeded", "failed"] {
        let mut state = shared(CORRELATION, outcome);
        let answer = payload(&mut state, CORRELATION);
        answer["responseId"] = "response-01".into();
        answer["agentId"] = "agent-01".into();
        answer["createdAt"] = "2026-09-17T11:00:00+00:00".into();
        answer["finishReason"] = "stop".into();
        answer["usage"] =
            json!({"inputTokenCount": 3, "outputTokenCount": 0, "totalTokenCount": 3});
        answer["extensionData"] = json!({"provider": {"nested": [null, false, 0]}});
        let answer = run([text_of(&state)], false, 1).await.response;
        assert!(answer.text().contains("canonical answer"));
        assert_eq!(answer.response_id.as_deref(), Some("response-01"));
        assert_eq!(answer.agent_id.as_deref(), Some("agent-01"));
        assert_eq!(
            answer.created_at.as_deref(),
            Some("2026-09-17T11:00:00+00:00")
        );
        let json = json!(answer);
        assert_eq!(json["finish_reason"], "stop");
        assert_eq!(json["usage_details"]["input_token_count"], 3);
        let properties = &json["additional_properties"];
        assert_eq!(properties["provider"], json!({"nested": [null, false, 0]}));
        if outcome == "failed" {
            assert_eq!(properties["durable_status"], "error");
            assert_eq!(properties["correlation_id"], CORRELATION);
            assert_eq!(errors(&answer)[0].0, "provider_failure");
        } else {
            assert_eq!(errors(&answer), []);
        }
    }
}

/// The end of a turn whose answer is no longer there.
fn assert_gone(answer: &agent_framework_durable::RunAnswer, outcome: &str) {
    let text = answer.response.text();
    assert_eq!(code(answer), "response_expired", "{text}");
    let properties = &answer.response.additional_properties;
    assert_eq!(properties["durable_status"], "already_completed");
    assert_eq!(properties["durable_outcome"], outcome);
    assert_eq!(answer.value, None);
}

#[tokio::test(start_paused = true)]
async fn test_client_completed_receipts_are_terminal_even_with_a_requested_model() {
    for outcome in ["succeeded", "failed"] {
        let expired = "2026-09-17T12:00:00+00:00";
        let mut state = shared(CORRELATION, outcome);
        state["data"]["terminalResults"][CORRELATION]["resultExpiresAt"] = expired.into();
        state["data"]["completionReceipts"][CORRELATION]["resultExpiresAt"] = expired.into();
        assert_gone(&run([text_of(&state)], true, 1).await, outcome);

        let mut state = shared(CORRELATION, outcome);
        state["data"]["terminalResults"] = json!({});
        let receipt = &mut state["data"]["completionReceipts"][CORRELATION];
        receipt["resultState"] = "unavailable".into();
        receipt["resultUnavailableAt"] = expired.into();
        assert_gone(&run([text_of(&state)], true, 1).await, outcome);
    }
}

#[tokio::test(start_paused = true)]
async fn test_client_observes_exact_expiry_without_pruning_the_snapshot() {
    for (deadline, is_gone) in [
        ("2026-09-17T12:00:00.123455999999999999Z", true),
        ("2026-09-17T17:30:00.123456+05:30", true),
        ("2026-09-17T12:00:00.123456000000000001Z", false),
    ] {
        let mut state = good();
        for part in ["terminalResults", "completionReceipts"] {
            state["data"][part][CORRELATION]["resultExpiresAt"] = deadline.into();
        }
        let now = "2026-09-17T12:00:00.123456Z";
        let answer = run_at(now, [text_of(&state)], false, 1).await;
        if is_gone {
            assert_gone(&answer, "succeeded");
        } else {
            assert_eq!(answer.response.text(), "canonical answer");
            assert_eq!(errors(&answer.response), []);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn test_client_missing_state_keeps_bounded_timeout_behavior() {
    let answer = run([Ok(None), Ok(None), Ok(None)], true, 3).await;
    assert_eq!(code(&answer), "response_timeout");
}

#[tokio::test(start_paused = true)]
async fn test_invalid_stored_state_is_terminal_without_retry_or_typed_validation() {
    let mut newer = good();
    newer["schemaVersion"] = "3.0.0".into();
    let mut without_results = good();
    without_results["data"]
        .as_object_mut()
        .unwrap()
        .remove("terminalResults");
    let mut other_receipt = good();
    other_receipt["data"]["completionReceipts"][CORRELATION]["correlationId"] = "other".into();
    let texts = [newer, without_results, other_receipt].map(|state| state.to_string());
    for text in texts.into_iter().chain(["{not-json".to_owned()]) {
        let answer = run([Ok(Some(text)), text_of(&good())], true, 1).await;
        let expected = (
            "state_read_error".to_owned(),
            "Failed to read the stored agent response.".to_owned(),
        );
        assert_eq!(errors(&answer.response), [expected]);
        assert_eq!(
            json!(answer.response.additional_properties),
            json!({"durable_status": "error", "correlation_id": CORRELATION})
        );
        assert_eq!(answer.value, None);
    }
}

#[tokio::test(start_paused = true)]
async fn test_client_retained_typed_value_wins_over_conflicting_text() {
    for value in small_values() {
        let mut state = good();
        let answer = payload(&mut state, CORRELATION);
        answer["value"] = value.clone();
        answer["messages"][0]["contents"][0]["text"] = "42".into();
        let answer = run([text_of(&state)], true, 1).await;
        assert_eq!(answer.value, Some(value));
        assert_eq!(answer.response.text(), "42");
        assert_eq!(errors(&answer.response), []);
    }
}

#[tokio::test(start_paused = true)]
async fn test_shared_absent_value_is_not_inferred_from_text_for_a_typed_caller() {
    for text in ["{\"answer\":7}", "42", "null", ""] {
        let mut state = good();
        let answer = payload(&mut state, CORRELATION);
        answer.as_object_mut().unwrap().remove("value");
        answer["messages"][0]["contents"][0]["text"] = text.into();
        let answer = run([text_of(&state)], true, 1).await;
        assert_eq!(code(&answer), "response_processing_error");
        assert_eq!(answer.value, None);
        // Without a format there is nothing to miss.
        let answer = run([text_of(&state)], false, 1).await;
        assert_eq!(errors(&answer.response), []);
        assert_eq!(answer.value, None);
    }
}

#[tokio::test(start_paused = true)]
async fn test_client_blank_success_does_not_poll_again_or_fall_back_to_history() {
    for messages in [
        json!([]),
        json!([{"role": "assistant", "contents": []}]),
        json!([{"role": "assistant", "contents": [{"$type": "text", "text": ""}]}]),
    ] {
        let mut state = good();
        state["data"]["conversationHistory"] = json!([{
            "$type": "response", "correlationId": CORRELATION,
            "messages": [{"role": "assistant", "contents": [{"$type": "text", "text": "stale"}]}],
        }]);
        payload(&mut state, CORRELATION)["messages"] = messages.clone();
        let answer = run([text_of(&state)], false, 1).await.response;
        assert_eq!(answer.text(), "");
        assert_eq!(answer.messages.len(), messages.as_array().unwrap().len());
        assert_eq!(errors(&answer), []);
    }
}

#[tokio::test(start_paused = true)]
async fn test_client_provider_hints_cannot_reclassify_an_available_result() {
    for (outcome, other) in [("succeeded", "failed"), ("failed", "succeeded")] {
        for hint in ["accepted", "already_completed"] {
            let mut state = shared(CORRELATION, outcome);
            payload(&mut state, CORRELATION)["extensionData"] =
                json!({"durable_status": hint, "durable_outcome": other});
            let answer = run([text_of(&state)], true, 1).await;
            let properties = &answer.response.additional_properties;
            assert_eq!(properties["durable_outcome"], outcome);
            let status = (outcome == "failed").then_some(&json!("error")).cloned();
            assert_eq!(properties.get("durable_status").cloned(), status);
            assert_eq!(answer.value, Some(json!({"answer": 7})));
            assert_eq!(
                errors(&answer.response).len(),
                usize::from(outcome == "failed")
            );
        }
    }
}

#[tokio::test(start_paused = true)]
async fn test_client_waits_for_the_exact_correlation_then_stops() {
    let others = [
        CORRELATION.to_uppercase(),
        format!(" {CORRELATION} "),
        format!("{CORRELATION}0"),
    ];
    for other in others {
        let pending = shared(&other, "succeeded");
        let answer = run([text_of(&pending), text_of(&good())], false, 2).await;
        assert_eq!(answer.response.text(), "canonical answer");
    }
}

#[tokio::test(start_paused = true)]
async fn test_client_v2_transcript_alone_is_not_a_result() {
    let mut state = good();
    state["data"]["conversationHistory"] = json!([{
        "$type": "response", "correlationId": CORRELATION,
        "messages": [{"role": "assistant", "contents": [{"$type": "text", "text": "stale"}]}],
    }]);
    state["data"]["terminalResults"] = json!({});
    state["data"]["completionReceipts"] = json!({});
    let answer = run([(); 3].map(|()| text_of(&state)), true, 3).await;
    let expected = (
        "response_timeout".to_owned(),
        "Timeout waiting for agent response after 3 attempts".to_owned(),
    );
    assert_eq!(errors(&answer.response), [expected]);
    assert!(!answer.response.text().contains("stale"));
}

#[tokio::test(start_paused = true)]
async fn test_legacy_client_keeps_transcript_text_parsing_and_format_errors() {
    for version in ["1.0.0", "1.1.0", "1.2.0"] {
        // The caller reads the fields of the value itself. Here only a text that is no JSON is wrong.
        for (text, is_good) in [("{\"answer\":7}", true), ("no JSON", false)] {
            let state = json!({"schemaVersion": version, "data": {"conversationHistory": [{
                "$type": "response", "correlationId": CORRELATION,
                "createdAt": "2026-09-17T11:00:00+00:00",
                "messages": [{"role": "assistant", "contents": [{"$type": "text", "text": text}]}],
                "usage": {"inputTokenCount": null, "outputTokenCount": 1, "totalTokenCount": null},
            }]}});
            let answer = run([text_of(&state)], true, 1).await;
            if is_good {
                assert_eq!(answer.value, Some(json!({"answer": 7})));
                assert_eq!(answer.response.text(), text);
                let created = answer.response.created_at.as_deref();
                assert_eq!(created, Some("2026-09-17T11:00:00+00:00"));
                let usage = json!(answer.response.usage_details.unwrap());
                assert_eq!(usage["output_token_count"], 1);
            } else {
                assert_eq!(code(&answer), "response_processing_error");
            }
        }
    }
}

#[tokio::test(start_paused = true)]
async fn test_public_client_polling_controls_still_reach_the_executor() {
    for (reads, pause, expected) in [(0, 0, 1), (2, 750, 2)] {
        let desk = Counter::default();
        let polling = Polling::every(Duration::from_millis(pause), reads);
        let agent = desk
            .client()
            .with_polling(polling)
            .agent("assistant")
            .unwrap();
        let request = DurableRunRequest::new("question", "c").unwrap();
        let answer = agent.ask(&request, None).await.unwrap();
        assert_eq!(code(&answer), "response_timeout");
        assert_eq!((desk.signals().len(), desk.reads().len()), (1, expected));
    }
}

#[tokio::test(start_paused = true)]
async fn test_metadata_get_state_failure_remains_a_retryable_sdk_read() {
    let answer = run([Err(offline()), text_of(&good())], false, 2).await;
    assert_eq!(answer.response.text(), "canonical answer");
    let answer = run([Err(offline()), Err(offline()), Err(offline())], false, 3).await;
    assert_eq!(code(&answer), "response_timeout");
}

#[tokio::test(start_paused = true)]
async fn test_client_fire_and_forget_signals_and_returns_acceptance_without_reading() {
    let desk = Counter::new([Err(offline())]);
    let mut request = typed();
    request.wait_for_response = false;
    let agent = desk.agent("assistant", 3);
    let answer = agent.ask(&request, None).await.unwrap();
    assert_eq!(answer.response.messages.len(), 1);
    assert_eq!(answer.response.messages[0].role.as_str(), "system");
    let text = answer.response.text();
    for part in ["accepted", "background", request.correlation_id.as_str()] {
        assert!(text.contains(part), "{text}");
    }
    assert_eq!(answer.value, None);
    assert_eq!(desk.reads(), []);
    assert_eq!(desk.request(), request);
}

/// The answer of a state as its entity gives it back.
fn inline(state: &Value) -> Value {
    let state = read(state);
    let mut answer = json!(state.response("c", noon()).unwrap().unwrap());
    if let Some(value) = state
        .result("c")
        .unwrap()
        .and_then(|stored| stored.value().cloned())
    {
        answer["value"] = value;
    }
    answer
}

#[tokio::test]
async fn test_real_task_delivers_inline_core_values_through_the_orchestration_shim() {
    for value in small_values() {
        let raw = json!({
            "type": "agent_response", "response_id": "inline-01", "value": value,
            "messages": [{"role": "assistant", "contents": [{"type": "text", "text": "42"}]}],
            "additional_properties": {"provider": [null, false]},
        });
        let played = ask(typed(), Ok(raw)).await;
        assert_eq!(played.output()["value"], value);
        let answer = response(&played);
        assert_eq!(answer.text(), "42");
        assert_eq!(answer.response_id.as_deref(), Some("inline-01"));
        assert_eq!(
            json!(answer.additional_properties),
            json!({"provider": [null, false]})
        );
        assert_eq!(played.calls[0].operation, "run");
    }
}

#[tokio::test]
async fn test_real_task_accepts_projected_shared_results_as_inline_core_responses() {
    for outcome in ["succeeded", "failed"] {
        let mut state = finished(outcome, false, false);
        state["data"]["terminalResults"]["c"]["response"]["value"] = json!({"answer": 7});
        let played = ask(typed(), Ok(inline(&state))).await;
        assert_eq!(played.output()["value"], json!({"answer": 7}));
        let status = response(&played)
            .additional_properties
            .get("durable_status")
            .cloned();
        assert_eq!(status, (outcome == "failed").then(|| json!("error")));

        let played = ask(typed(), Ok(inline(&finished(outcome, false, true)))).await;
        assert_eq!(played.output()["value"], json!(null));
        let answer = response(&played);
        assert_eq!(
            answer.additional_properties["durable_status"],
            "already_completed"
        );
        assert_eq!(answer.additional_properties["durable_outcome"], outcome);
    }
}

#[tokio::test]
async fn test_real_task_propagates_the_child_failure_without_response_conversion() {
    let error = Error::new(ErrorKind::Agent, "original provider failure");
    let played = ask(typed(), Err(error)).await;
    assert!(played.failure().contains("original provider failure"));
}

#[tokio::test]
async fn test_real_task_does_not_reinterpret_shared_content_as_inline_core_content() {
    let state = finished("succeeded", false, false);
    let raw = state["data"]["terminalResults"]["c"]["response"].clone();
    let played = ask(request(true), Ok(raw)).await;
    assert!(played.failure().contains("not an answer"));
}

#[tokio::test]
async fn test_orchestration_fire_and_forget_still_returns_a_completed_acceptance_task() {
    let played = ask(request(false), Err(offline())).await;
    let answer = response(&played);
    assert_eq!(answer.messages[0].role.as_str(), "system");
    assert!(answer.text().contains("accepted"));
    assert!(answer.text().contains("test-789"));
    let input = played.calls[0].input.as_ref().unwrap();
    assert_eq!(input["wait_for_response"], false);
}

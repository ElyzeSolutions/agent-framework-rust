//! Port of `test_native_poll_boundary.py`: what a caller learns from each state that the scheduler can give.

use agent_framework_core::types::{JsonMap, Result, Role};
use agent_framework_core::{JsonSchemaFormat, ResponseFormat};
use agent_framework_durable::{AgentSessionId, DurableRunRequest, DurableSession, RunAnswer};
use agent_framework_testkit::Logs;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;

use crate::caller::{Counter, errors, offline};
use crate::state::{at, map};

pub const CORRELATION: &str = "poll-boundary-request";
const COMPLETED: &str = "2026-09-17T11:00:00+00:00";
const DEADLINE: &str = "2026-09-17T12:00:00+00:00";
const SENTINEL: &str = "PRIVATE-STORED-PAYLOAD";

pub fn shared(id: &str, outcome: &str) -> Value {
    let mut result = json!({
        "correlationId": id, "outcome": outcome, "completedAt": COMPLETED,
        "response": {
            "messages": [{
                "role": "assistant",
                "contents": [{"$type": "text", "text": "canonical answer"}],
            }],
            "value": {"answer": 7},
        },
    });
    if outcome == "failed" {
        result["error"] = json!({"code": "provider_failure", "message": "Authoritative failure"});
    }
    json!({
        "schemaVersion": "2.0.0",
        "future": {"opaque": [SENTINEL, null, false, 0]},
        "data": {
            "conversationHistory": [],
            "terminalResults": {id: result},
            "completionReceipts": {id: {
                "correlationId": id, "outcome": outcome, "completedAt": COMPLETED,
                "resultState": "available",
            }},
        },
    })
}

pub fn good() -> Value {
    shared(CORRELATION, "succeeded")
}

/// Notes of a later program that this one cannot read.
fn unreadable_fields() -> Value {
    json!({"profile": "agent-framework-python.core-fields", "version": 1, "fields": null})
}

pub fn payload<'a>(state: &'a mut Value, id: &str) -> &'a mut Value {
    &mut state["data"]["terminalResults"][id]["response"]
}

fn legacy(entry: &Value) -> Value {
    json!({"schemaVersion": "1.1.0", "data": {"conversationHistory": [entry]}})
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "it stands for a read of the scheduler"
)]
pub fn text_of(state: &Value) -> Result<Option<String>> {
    Ok(Some(state.to_string()))
}

fn options() -> JsonMap {
    map(json!({"temperature": 0, "metadata": {"caller": [false, 0]}}))
}

/// Asks with at most three reads, and checks that there were `reads` of them.
pub async fn run(
    states: impl IntoIterator<Item = Result<Option<String>>>,
    is_typed: bool,
    reads: usize,
) -> RunAnswer {
    run_at(DEADLINE, states, is_typed, reads).await
}

/// The same with this time on the clock of the caller.
pub async fn run_at(
    now: &str,
    states: impl IntoIterator<Item = Result<Option<String>>>,
    is_typed: bool,
    reads: usize,
) -> RunAnswer {
    let desk = Counter::new(states);
    let client = desk
        .client()
        .with_clock(Arc::new(crate::state::At(at(now))));
    let polling = agent_framework_durable::Polling::every(Duration::from_millis(250), 3);
    let agent = client.with_polling(polling).agent("assistant").unwrap();
    let mut request = DurableRunRequest::new("question", CORRELATION).unwrap();
    request.options = options();
    request.response_format = is_typed.then(|| {
        ResponseFormat::JsonSchema(JsonSchemaFormat {
            name: "Answer".to_owned(),
            schema: json!({"type": "object"}).into(),
            strict: true,
            description: None,
        })
    });
    let address = AgentSessionId::new("assistant", "poll-boundary-session");
    let start = tokio::time::Instant::now();
    let answer = agent
        .ask(&request, Some(&DurableSession::at(&address)))
        .await;
    assert_eq!(start.elapsed().as_millis(), 250 * reads as u128);
    assert_eq!(desk.reads(), vec![address.entity().unwrap(); reads]);
    let signal = &desk.signals()[0];
    assert_eq!(
        (signal.entity.clone(), signal.operation.as_str()),
        (address.entity().unwrap(), "run")
    );
    assert_eq!(desk.request(), request);
    answer.unwrap()
}

fn code(answer: &RunAnswer) -> String {
    let errors = errors(&answer.response);
    assert_eq!(errors.len(), 1);
    errors[0].0.clone()
}

fn invalid_states() -> Vec<(&'static str, String)> {
    let changed = |change: fn(&mut Value)| {
        let mut state = good();
        change(&mut state);
        state.to_string()
    };
    let old_entry = json!({"$type": SENTINEL, "createdAt": COMPLETED, "messages": []});
    // Without the profile, Python also refuses it. Here it is a closed content then.
    let profile = json!({"profile": "agent-framework-python.content", "version": 1});
    let closed = json!({"$type": "unknown", "content": null, "pythonContentEncoding": profile});
    let old_answer = json!({
        "$type": "response", "correlationId": CORRELATION, "createdAt": COMPLETED,
        "messages": [{"role": "assistant", "contents": [closed]}],
    });
    vec![
        ("malformed-json", format!("{{{SENTINEL}")),
        ("null", "null".to_owned()),
        ("false", "false".to_owned()),
        ("zero", "0".to_owned()),
        ("empty-array", "[]".to_owned()),
        (
            "future-version",
            changed(|state| state["schemaVersion"] = json!("3.0.0")),
        ),
        (
            "missing-collections",
            changed(|state| {
                state["data"]
                    .as_object_mut()
                    .unwrap()
                    .remove("terminalResults");
            }),
        ),
        (
            "receipt-mismatch",
            changed(|state| {
                state["data"]["completionReceipts"][CORRELATION]["correlationId"] = json!("other");
            }),
        ),
        ("legacy-discriminator", legacy(&old_entry).to_string()),
        (
            "response-profile",
            changed(|state| {
                payload(state, CORRELATION)["pythonCoreFields"] = unreadable_fields();
            }),
        ),
        (
            "message-profile",
            changed(|state| {
                payload(state, CORRELATION)["messages"][0]["pythonCoreFields"] =
                    unreadable_fields();
            }),
        ),
        (
            "content-profile",
            changed(|state| {
                let message = &mut payload(state, CORRELATION)["messages"][0];
                message["contents"][0]["pythonCoreFields"] = unreadable_fields();
            }),
        ),
        ("legacy-projection", legacy(&old_answer).to_string()),
    ]
}

#[tokio::test(start_paused = true)]
async fn test_native_stored_error_stops_before_a_later_valid_response() {
    for (case, state) in invalid_states() {
        for is_typed in [false, true] {
            let logs = Logs::start();
            let answer = run([Ok(Some(state.clone())), text_of(&good())], is_typed, 1).await;
            let is_projection = case.ends_with("-profile") || case == "legacy-projection";
            let expected = if is_projection {
                (
                    "response_projection_error",
                    "Failed to project the stored agent response.",
                )
            } else {
                (
                    "state_read_error",
                    "Failed to read the stored agent response.",
                )
            };
            let errors = errors(&answer.response);
            let (code, text) = errors.first().unwrap_or_else(|| panic!("no error: {case}"));
            assert_eq!((code.as_str(), text.as_str()), expected, "{case}");
            let properties = json!({"durable_status": "error", "correlation_id": CORRELATION});
            assert_eq!(json!(answer.response.additional_properties), properties);
            assert_eq!(answer.response.messages.len(), 1);
            assert_eq!(answer.response.messages[0].role, Role::SYSTEM);
            assert_eq!(answer.value, None);
            assert!(answer.response.created_at.is_some());
            assert_eq!(logs.warnings().len(), 1, "{case}");
            assert!(!format!("{:?}{}", logs.texts(), json!(answer.response)).contains(SENTINEL));
        }
    }
}

#[tokio::test(start_paused = true)]
async fn test_native_sdk_read_failures_remain_retryable() {
    let answer = run([Err(offline()), text_of(&good())], true, 2).await;
    assert_eq!(answer.value, Some(json!({"answer": 7})));
    assert_eq!(answer.response.text(), "canonical answer");
    assert_eq!(errors(&answer.response), []);
    let answer = run([Err(offline()), Err(offline()), Err(offline())], true, 3).await;
    assert_eq!(code(&answer), "response_timeout");
}

#[tokio::test(start_paused = true)]
async fn test_native_absence_stays_pending() {
    // Another request has an answer that nobody can read. That is not our failure.
    let mut other = shared("other", "succeeded");
    payload(&mut other, "other")["pythonCoreFields"] = unreadable_fields();
    let pending = [
        None,
        Some(String::new()),
        Some("{}".to_owned()),
        Some(other.to_string()),
    ];
    for state in pending {
        let answer = run([Ok(state.clone()), text_of(&good())], true, 2).await;
        assert_eq!(answer.value, Some(json!({"answer": 7})));
        assert_eq!(errors(&answer.response), []);
        let answer = run([(); 3].map(|()| Ok(state.clone())), true, 3).await;
        assert_eq!(code(&answer), "response_timeout");
    }
}

#[tokio::test(start_paused = true)]
async fn test_native_authoritative_outcomes_remain_terminal() {
    for outcome in ["succeeded", "failed"] {
        for delivery in ["available", "expired", "unavailable"] {
            let mut state = shared(CORRELATION, outcome);
            if outcome == "failed" {
                payload(&mut state, CORRELATION)["value"] = json!({"answer": "not-an-integer"});
            }
            if delivery == "expired" {
                for part in ["terminalResults", "completionReceipts"] {
                    state["data"][part][CORRELATION]["resultExpiresAt"] = json!(DEADLINE);
                }
                // Nobody looks into an answer whose time is over.
                payload(&mut state, CORRELATION)["pythonCoreFields"] = unreadable_fields();
            } else if delivery == "unavailable" {
                state["data"]["terminalResults"] = json!({});
                let receipt = &mut state["data"]["completionReceipts"][CORRELATION];
                receipt["resultState"] = json!("unavailable");
                receipt["resultUnavailableAt"] = json!(DEADLINE);
            }
            let answer = run([text_of(&state), text_of(&good())], true, 1).await;
            let properties = &answer.response.additional_properties;
            if delivery != "available" {
                assert_eq!(code(&answer), "response_expired");
                let expected = json!({
                    "durable_status": "already_completed", "correlation_id": CORRELATION,
                    "durable_outcome": outcome,
                });
                assert_eq!(json!(properties), expected);
                assert_eq!(answer.value, None);
            } else if outcome == "failed" {
                let expected = (
                    "provider_failure".to_owned(),
                    "Authoritative failure".to_owned(),
                );
                assert_eq!(errors(&answer.response), [expected]);
                assert_eq!(properties["durable_status"], "error");
                assert_eq!(answer.value, Some(json!({"answer": "not-an-integer"})));
            } else {
                assert_eq!(errors(&answer.response), []);
                assert_eq!(answer.value, Some(json!({"answer": 7})));
            }
        }
    }
}

fn old_answer(kind: &str, time: &Value) -> Value {
    legacy(&json!({
        "$type": kind, "correlationId": CORRELATION, "createdAt": time,
        "messages": [{"role": "assistant", "contents": [{"$type": "text", "text": "legacy answer"}]}],
    }))
}

#[tokio::test(start_paused = true)]
async fn test_native_legacy_timestamp_warning_never_renders_stored_values() {
    for time in [json!(SENTINEL), json!({"private": SENTINEL})] {
        for kind in ["response", SENTINEL] {
            let logs = Logs::start();
            let states = [text_of(&old_answer(kind, &time)), text_of(&good())];
            let answer = run(states, false, 1).await;
            if kind == "response" {
                assert_eq!(answer.response.text(), "legacy answer");
                assert_eq!(errors(&answer.response), []);
                // Python takes the time of the read. Here a time that nobody knows is no time.
                assert_eq!(answer.response.created_at, None);
            } else {
                assert_eq!(code(&answer), "state_read_error");
            }
            assert!(!format!("{:?}{}", logs.texts(), json!(answer.response)).contains(SENTINEL));
        }
    }
}

#[tokio::test(start_paused = true)]
async fn test_native_unknown_timezone_does_not_escape_through_python_warnings() {
    let time = json!("2026-09-23 11:00:00 QZXWV");
    let logs = Logs::start();
    let answer = run([text_of(&old_answer("response", &time))], false, 1).await;
    assert_eq!(answer.response.text(), "legacy answer");
    assert!(!format!("{:?}{}", logs.texts(), json!(answer.response)).contains("QZXWV"));
    let answer = run([text_of(&old_answer("unsupported", &time))], false, 1).await;
    assert_eq!(code(&answer), "state_read_error");
}

#[tokio::test(start_paused = true)]
async fn test_native_post_read_typed_errors_do_not_become_state_errors_or_timeouts() {
    // Without a saved value the text must have the form. A value with other fields goes to the caller, who reads it into a type.
    let mut state = good();
    let answer = payload(&mut state, CORRELATION);
    answer.as_object_mut().unwrap().remove("value");
    answer["messages"][0]["contents"][0]["text"] = json!(SENTINEL);
    let logs = Logs::start();
    let answer = run([text_of(&state), text_of(&good())], true, 1).await;
    let (code, text) = &errors(&answer.response)[0];
    let expected = (
        "response_processing_error",
        "Failed to process the agent response.",
    );
    assert_eq!((code.as_str(), text.as_str()), expected);
    assert_eq!(logs.warnings().len(), 1);
    assert!(!format!("{:?}{}", logs.texts(), json!(answer.response)).contains(SENTINEL));
}

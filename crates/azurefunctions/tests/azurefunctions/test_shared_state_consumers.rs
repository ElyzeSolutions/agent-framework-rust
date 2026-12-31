use agent_framework_core::types::Message;
use agent_framework_core::{ChatOptions, ResponseFormat};
use agent_framework_durable::durabletask::task_registry::Orchestration;
use serde_json::{Value, json};

use crate::host::{CORRELATION, Echo, Read, app};
use crate::reader::{
    AGENT, ERROR, EXPIRED, Reader, SESSION, check_names, history_entry, legacy, over, request,
    shared_state, wire_response,
};
use crate::replay::{Replay, asked, end};

const OUTCOME: &str = "x-ms-durable-outcome";
const SESSION_HEADER: &str = "x-ms-session-id";

fn falsy() -> [Value; 6] {
    [
        json!(null),
        json!(0),
        json!(false),
        json!(""),
        json!([]),
        json!({}),
    ]
}

#[tokio::test]
async fn test_http_shared_success_delivers_snapshot_and_falsey_values() {
    for value in falsy().into_iter().chain([json!({"answer": 42})]) {
        let mut stored = wire_response("Readable answer");
        stored["value"] = value.clone();
        stored["futureResponse"] = json!({"opaque": [0, false, null]});
        let reader = Reader::of(shared_state("succeeded", stored));

        let (status, body) = reader.json().await;

        assert_eq!(status, 200);
        check_names(&body);
        assert_eq!(body.as_object().unwrap().len(), 11);
        assert_eq!(body["response"], "Readable answer");
        assert_eq!(body["status"], "success");
        assert_eq!(body["message"], "question");
        assert_eq!(body["messageCount"], 0);
        let answer = &body["agentResponse"];
        assert_eq!(answer.get("value"), Some(&value));
        assert_eq!(answer.get("futureResponse"), None);
        assert_eq!(answer["response_id"], "response-1");
        assert_eq!(answer["agent_id"], "agent-1");
        assert_eq!(answer["finish_reason"], "stop");
        assert_eq!(answer["usage_details"]["total_token_count"], 5);
        assert_eq!(answer["messages"][0]["author_name"], "writer");
        assert_eq!(answer["messages"][0]["message_id"], "answer-message");
        assert_eq!(
            answer["additional_properties"],
            json!({"provider": {"labels": ["response"]}})
        );
        assert_eq!(reader.0.reads(), 1);
    }
}

#[tokio::test]
async fn test_plain_text_shared_empty_success_never_echoes_input() {
    for value in falsy() {
        let mut stored = wire_response("");
        stored["value"] = value;

        let reply = Reader::of(shared_state("succeeded", stored)).text().await;

        assert_eq!((reply.status.as_u16(), reply.body.as_str()), (200, ""));
        assert_eq!(reply.header(SESSION_HEADER), Some(SESSION));
        assert_eq!(reply.header(OUTCOME), None);
    }
}

#[tokio::test]
async fn test_http_unavailable_preserves_receipt_outcome_and_stops_polling() {
    for outcome in ["succeeded", "failed"] {
        for availability in ["expired", "unavailable"] {
            let mut state = over(outcome, availability);
            state["data"]["conversationHistory"] = json!([history_entry(false)]);

            let reader = Reader::of(state.clone());
            let reply = reader.text().await;
            assert_eq!((reply.status.as_u16(), reply.body.as_str()), (410, EXPIRED));
            assert_eq!(reply.header(SESSION_HEADER), Some(SESSION));
            assert_eq!(reply.header(OUTCOME), Some(outcome));
            assert_eq!(reader.0.reads(), 1);

            let reader = Reader::of(state);
            let (status, body) = reader.json().await;
            assert_eq!(status, 410);
            check_names(&body);
            assert_eq!(body["status"], "completed_unavailable");
            assert_eq!(body["response"], Value::Null);
            assert_eq!(body["errorCode"], "response_expired");
            assert_eq!(body["error"], EXPIRED);
            assert_eq!(body["outcome"], outcome);
            assert_eq!(body["messageCount"], 1);
            assert_eq!(
                body["agentResponse"]["additional_properties"],
                json!({
                    "durable_status": "already_completed",
                    "durable_outcome": outcome,
                    "correlation_id": CORRELATION,
                })
            );
            assert_eq!(reader.0.reads(), 1);
        }
    }
}

#[tokio::test]
async fn test_live_failed_receipt_overrides_provider_delivery_hints() {
    for hint in [None, Some("accepted"), Some("already_completed")] {
        let mut stored = wire_response(r#"{"answer":"invalid"}"#);
        stored["value"] = json!({"answer": "invalid"});
        if let Some(hint) = hint {
            stored["extensionData"]["durable_status"] = hint.into();
        }
        let messages = stored["messages"].as_array_mut().unwrap();
        let tool = json!({"$type": "error", "message": "Tool-only error"});
        messages.insert(0, json!({"role": "tool", "contents": [tool]}));
        let error = json!({"$type": "error", "errorCode": "response_expired", "message": ERROR});
        messages.push(json!({"role": "system", "contents": [error]}));
        let state = shared_state("failed", stored);

        let reply = Reader::of(state.clone()).text().await;
        assert_eq!((reply.status.as_u16(), reply.body.as_str()), (500, ERROR));
        assert_eq!(reply.header(OUTCOME), None);

        let (status, body) = Reader::of(state).json().await;
        assert_eq!(status, 500);
        check_names(&body);
        assert_eq!(body["status"], "error");
        assert_eq!(body["response"], Value::Null);
        assert_eq!(body["error"], ERROR);
        assert_eq!(body["errorCode"], "schema_error");
        assert_eq!(body.get("outcome"), None);
        let answer = &body["agentResponse"];
        assert_eq!(answer["value"], json!({"answer": "invalid"}));
        assert_eq!(answer["additional_properties"]["durable_status"], "error");
    }
}

#[tokio::test]
async fn test_failed_partial_without_error_content_delivers_record_diagnostic() {
    let state = shared_state("failed", wire_response("Incomplete answer"));

    let (status, body) = Reader::of(state).json().await;

    assert_eq!(status, 500);
    assert_eq!(body["error"], ERROR);
    assert_eq!(body["errorCode"], "schema_error");
    let messages = body["agentResponse"]["messages"].as_array().unwrap();
    let error = &messages.last().unwrap()["contents"][0];
    // The details of an error are a text here, so other JSON is in the text.
    assert_eq!(error["error_details"], r#"{"retryable":false}"#);
}

#[tokio::test]
async fn test_success_receipt_ignores_provider_delivery_hints_and_tool_errors() {
    for hint in ["accepted", "already_completed"] {
        let mut stored = wire_response("Readable answer");
        stored["extensionData"]["durable_status"] = hint.into();
        let error = json!({"$type": "error", "errorCode": "response_expired"});
        let messages = stored["messages"].as_array_mut().unwrap();
        messages.push(json!({"role": "tool", "contents": [error]}));

        let (status, body) = Reader::of(shared_state("succeeded", stored)).json().await;

        assert_eq!(status, 200);
        assert_eq!(body["status"], "success");
        assert_eq!(body["response"], "Readable answer");
        let properties = &body["agentResponse"]["additional_properties"];
        assert_eq!(properties.get("durable_status"), None);
    }
}

#[tokio::test]
async fn test_conflicting_success_evidence_is_an_explicit_read_error() {
    let mut with_status = wire_response("Readable answer");
    with_status["extensionData"]["durable_status"] = "error".into();
    let mut with_error = wire_response("Readable answer");
    let error = json!({"$type": "error", "errorCode": "response_expired"});
    let messages = with_error["messages"].as_array_mut().unwrap();
    messages.push(json!({"role": "system", "contents": [error]}));

    for stored in [with_status, with_error] {
        let reader = Reader::of(shared_state("succeeded", stored));

        let (status, body) = reader.json().await;

        assert_eq!(status, 500);
        assert_eq!(body["status"], "error");
        assert_eq!(body["errorCode"], "state_read_error");
        assert_eq!(body["error"], "Failed to read the stored agent response.");
        assert_eq!(reader.0.reads(), 1);
    }
}

/// An empty text is no state here: a deleted conversation has none.
#[tokio::test]
async fn test_existing_malformed_state_is_not_normalized_or_polled_until_timeout() {
    for text in [
        "null",
        "[]",
        "false",
        "0",
        "not JSON",
        r#"{"data": {}}"#,
        r#"{"schemaVersion": "2.0.1", "data": {}}"#,
        r#"{"schemaVersion": "1.1.0", "data": null}"#,
        r#"{"schemaVersion": "2.0.0", "data": {"conversationHistory": []}}"#,
    ] {
        let reader = Reader::new([Read::Text(text)]);

        let (status, body) = reader.json().await;

        assert_eq!(status, 500, "{text}");
        assert_eq!(body["status"], "error");
        assert_eq!(body["errorCode"], "state_read_error");
        assert_eq!(body["response"], Value::Null);
        assert_eq!(reader.0.reads(), 1);
    }
}

/// Python gives the status 500. A caller would then send the request again, and the agent would do its work twice.
#[tokio::test]
async fn test_transport_read_failure_retains_bounded_retries() {
    let reader = Reader::new([Read::Offline]);

    let (status, body) = reader.json().await;

    assert_eq!(status, 202);
    assert_eq!(body["status"], "timeout");
    assert_eq!(reader.0.reads(), 3);
}

#[tokio::test]
async fn test_only_absent_completion_keeps_polling() {
    let mut only_history = shared_state("succeeded", wire_response("Readable answer"));
    only_history["data"]["completionReceipts"] = json!({});
    only_history["data"]["terminalResults"] = json!({});
    only_history["data"]["conversationHistory"] = json!([history_entry(false)]);

    for read in [
        Read::Missing,
        Read::State(json!({})),
        Read::State(only_history),
    ] {
        let reader = Reader::new([read]);

        let (status, body) = reader.json().await;

        assert_eq!(status, 202);
        assert_eq!(body["status"], "timeout");
        assert_eq!(reader.0.reads(), 3);
        assert_eq!(reader.0.signals().len(), 1);
    }
}

#[tokio::test]
async fn test_legacy_delivery_keeps_base_values_with_http_aliases() {
    for version in ["1.0.0", "1.1.0", "1.2.0"] {
        for (is_error, text) in [(false, "Legacy transcript answer"), (true, "")] {
            let (status, body) = Reader::of(legacy(version, is_error)).json().await;

            assert_eq!(status, 200);
            check_names(&body);
            assert_eq!(body["response"], text);
            assert_eq!(body["message"], "question");
            assert_eq!(body["status"], "success");
            assert_eq!(body["messageCount"], 1);
        }
    }
}

#[tokio::test]
async fn test_fire_and_forget_http_remains_202_without_state_read() {
    let quick = |is_text| request(is_text).with_header("x-ms-wait-for-response", "false");

    let reader = Reader::new([Read::Missing]);
    let reply = reader.send(quick(true)).await;
    assert_eq!(reply.status, 202);
    assert_eq!(reply.body, "Agent request accepted");
    assert_eq!(reader.0.reads(), 0);

    let reader = Reader::new([Read::Missing]);
    let reply = reader.send(quick(false)).await;
    assert_eq!(reply.status, 202);
    let body: Value = serde_json::from_str(&reply.body).unwrap();
    assert_eq!(
        body,
        json!({
            "response": "Agent request accepted",
            "message": "question",
            "sessionId": SESSION,
            "session_id": SESSION,
            "status": "accepted",
            "correlationId": CORRELATION,
            "correlation_id": CORRELATION,
        })
    );
    assert_eq!(reader.0.reads(), 0);
}

#[tokio::test]
async fn test_registered_agent_mcp_reports_unavailable_with_retained_outcome() {
    for outcome in ["succeeded", "failed"] {
        let error = Reader::of(over(outcome, "unavailable")).tool().await;

        let error = error.unwrap_err().to_string();
        assert!(error.contains("unavailable"), "{error}");
        assert!(error.contains(&format!("outcome: {outcome}")), "{error}");
        assert!(error.contains(EXPIRED), "{error}");
    }
}

#[tokio::test]
async fn test_registered_agent_mcp_empty_success_and_failure_are_distinct() {
    let state = |outcome| shared_state(outcome, wire_response(""));

    let error = Reader::of(state("failed")).tool().await.unwrap_err();
    assert!(error.to_string().contains(ERROR), "{error}");

    assert_eq!(Reader::of(state("succeeded")).tool().await.unwrap(), "");
}

/// A caller that reads only the text gets the reason, and never an empty body.
#[tokio::test]
async fn test_empty_non_success_text_still_uses_diagnostic() {
    let failed = Reader::of(shared_state("failed", wire_response("")))
        .text()
        .await;
    assert_eq!((failed.status.as_u16(), failed.body.as_str()), (500, ERROR));

    let late = Reader::new([Read::Missing]).text().await;
    assert_eq!(late.status, 202);
    assert!(late.body.contains("still processing"), "{}", late.body);

    let request = request(true).with_header("x-ms-wait-for-response", "false");
    let accepted = Reader::new([Read::Missing]).send(request).await;
    assert_eq!(accepted.body, "Agent request accepted");
}

/// The answer that a caller got over HTTP is also the result of an entity for an orchestration. The saved value counts, not the text.
#[tokio::test]
async fn test_http_snapshot_reaches_public_proxy_typed_task_without_reparsing_text() {
    for value in [json!({"answer": 42}), Value::Null] {
        let mut stored = wire_response("Not JSON, the retained value is authoritative");
        stored["value"] = value.clone();
        let (status, body) = Reader::of(shared_state("succeeded", stored)).json().await;
        assert_eq!(status, 200);
        let mut app = app([Echo::named(AGENT)]);
        let asks = app.orchestrated_agent(AGENT).unwrap();
        let code = move |context: &mut Orchestration<'_, '_>, _: Value| {
            let session = asks.create_session(context)?;
            let options = ChatOptions {
                response_format: Some(ResponseFormat::JsonObject),
                ..ChatOptions::default()
            };
            let request = asks.request(context, &[Message::user("question")], options)?;
            let answer = asks.ask(context, &request, &session)?;
            Ok(json!({"value": answer.value}))
        };
        app.tasks().orchestration("typed", "", [], code).unwrap();
        let mut run = Replay::new(app.into_handler().unwrap(), "typed");

        let (id, called) = asked(&run.start(&Value::Null).await);

        let target = called.target_instance_id.clone().unwrap();
        assert!(target.starts_with(&format!("@dafx-{AGENT}@")), "{target}");
        assert_eq!(called.operation, "run");
        let input: Value = serde_json::from_str(called.input.as_deref().unwrap()).unwrap();
        assert_eq!(input["orchestrationId"], "root");
        let done = run.completed(id, called, &body["agent_response"]).await;
        assert_eq!(end(&done), Ok(json!({"value": value})));
        assert_eq!(end(&run.again().await), Ok(json!({"value": value})));
    }
}

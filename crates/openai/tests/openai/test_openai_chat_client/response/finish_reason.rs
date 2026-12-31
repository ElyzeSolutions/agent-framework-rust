//! Why the model stopped.

use agent_framework_core::types::{FinishReason, OperationState};
use serde_json::{Value, json};

use crate::answers::{body, context, read, read_stream, with};

fn state(status: &str, reason: Option<&str>, output_type: Option<&str>) -> Value {
    with(json!({
        "id": "resp_done",
        "status": status,
        "incomplete_details": reason.map(|reason| json!({"reason": reason})),
        "output": output_type.map_or(json!([]), |kind| json!([{"type": kind}])),
    }))
}

#[test]
fn test_get_finish_reason_from_openai_response() {
    for (status, reason, output_type, expected) in [
        ("completed", None, None, Some(FinishReason::STOP)),
        (
            "completed",
            None,
            Some("function_call"),
            Some(FinishReason::TOOL_CALLS),
        ),
        (
            "incomplete",
            Some("max_output_tokens"),
            None,
            Some(FinishReason::LENGTH),
        ),
        (
            "incomplete",
            Some("content_filter"),
            None,
            Some(FinishReason::CONTENT_FILTER),
        ),
        ("failed", None, None, None),
        ("incomplete", Some("other"), None, None),
    ] {
        let answer = read(&state(status, reason, output_type), &context()).unwrap();
        assert_eq!(answer.finish_reason, expected);
    }
}

#[test]
fn test_parse_response_from_openai_sets_finish_reason() {
    let answer = read(&state("completed", None, None), &context()).unwrap();
    assert_eq!(answer.finish_reason, Some(FinishReason::STOP));
}

#[test]
fn test_streaming_terminal_response_sets_finish_reason() {
    for (status, reason, output_type, expected) in [
        ("completed", None, None, Some(FinishReason::STOP)),
        (
            "completed",
            None,
            Some("function_call"),
            Some(FinishReason::TOOL_CALLS),
        ),
        (
            "incomplete",
            Some("max_output_tokens"),
            None,
            Some(FinishReason::LENGTH),
        ),
        (
            "incomplete",
            Some("content_filter"),
            None,
            Some(FinishReason::CONTENT_FILTER),
        ),
        ("failed", None, None, None),
    ] {
        let event = json!({
            "type": format!("response.{status}"),
            "response": state(status, reason, output_type),
        });
        let read = read_stream(body(&[event]), context());
        assert_eq!(read.updates.len(), 1);
        assert_eq!(read.updates[0].finish_reason, expected);
        assert_eq!(
            read.updates[0].operation_state,
            Some(OperationState::Terminal)
        );
        assert_eq!(read.answer().finish_reason, expected);
    }
}

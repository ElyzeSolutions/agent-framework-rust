//! Answers that the service makes in the background. A token asks for them later.

use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, ChatResponse, ChatResponseUpdate, Content,
    ContinuationToken, ErrorKind, JsonMap, Message, OperationState,
};
use serde_json::{Value, json};

use crate::answers::{body, context, delta, read, read_stream, stream, stream_with, update, with};

fn token(response_id: &str) -> ContinuationToken {
    ContinuationToken(JsonMap::from_iter([(
        "response_id".into(),
        response_id.into(),
    )]))
}

#[test]
fn test_continuation_token_json_serializable() {
    let text = serde_json::to_string(&token("resp_abc123")).unwrap();
    assert_eq!(text, r#"{"response_id":"resp_abc123"}"#);
    let restored: ContinuationToken = serde_json::from_str(&text).unwrap();
    assert_eq!(restored, token("resp_abc123"));
}

#[test]
fn test_chat_response_with_continuation_token() {
    let body = with(json!({"id": "resp_123", "status": "in_progress"}));
    let answer = read(&body, &context()).unwrap();
    assert_eq!(answer.continuation_token, Some(token("resp_123")));
}

#[test]
fn test_chat_response_without_continuation_token() {
    let answer = ChatResponse::new(vec![Message::assistant("Hello")]);
    assert_eq!(answer.continuation_token, None);
}

#[test]
fn test_chat_response_update_with_continuation_token() {
    let update = ChatResponseUpdate {
        contents: vec![Content::text("chunk")],
        continuation_token: Some(token("resp_456")),
        ..ChatResponseUpdate::default()
    };
    let json = serde_json::to_value(&update).unwrap();
    assert_eq!(
        json["continuation_token"],
        json!({"response_id": "resp_456"})
    );
}

#[test]
fn test_agent_response_with_continuation_token() {
    let body = with(json!({"id": "resp_789", "status": "in_progress"}));
    let answer: AgentResponse = read(&body, &context()).unwrap().into();
    assert_eq!(answer.continuation_token, Some(token("resp_789")));
}

#[test]
fn test_agent_response_update_with_continuation_token() {
    let update: AgentResponseUpdate = update(progress("resp_012")).into();
    assert_eq!(update.continuation_token, Some(token("resp_012")));
}

/// Reads an answer in this state. The option `store` does not matter for the token.
fn check_state(status: &str, output: Value, expected: Option<ContinuationToken>) {
    let mut context = context();
    context.store = Some(false);
    let body = with(json!({"id": "resp_bg_123", "status": status, "output": output}));
    let answer = read(&body, &context).unwrap();
    assert_eq!(answer.continuation_token, expected);
}

#[test]
fn test_parse_response_from_openai_with_background_in_progress() {
    let output = json!([{"type": "message", "content": []}]);
    check_state("in_progress", output, Some(token("resp_bg_123")));
}

#[test]
fn test_parse_response_from_openai_with_background_queued() {
    let output = json!([{"type": "message", "content": []}]);
    check_state("queued", output, Some(token("resp_bg_123")));
}

#[test]
fn test_parse_response_from_openai_with_background_completed() {
    let text = json!({"type": "output_text", "text": "Final answer", "annotations": []});
    check_state(
        "completed",
        json!([{"type": "message", "content": [text]}]),
        None,
    );
}

fn progress(id: &str) -> Value {
    json!({"type": "response.in_progress", "response": {"id": id, "status": "in_progress"}})
}

fn created(id: &str, status: &str) -> Value {
    json!({"type": "response.created", "response": {"id": id, "status": status}})
}

#[test]
fn test_streaming_response_in_progress_sets_continuation_token() {
    let update = update(json!({
        "type": "response.in_progress",
        "response": {
            "id": "resp_stream_123",
            "conversation": {"id": "conv_456"},
            "status": "in_progress",
        },
    }));
    assert_eq!(update.continuation_token, Some(token("resp_stream_123")));
}

/// A stream always ends with an end of the answer, so the answer so far is what the joiner makes of the updates.
#[test]
fn test_streaming_tokenless_intermediate_update_preserves_continuation_token() {
    let read = stream(&[
        progress("resp_stream_123"),
        delta("output_text", "msg_1", "working"),
    ]);
    assert_eq!(read.updates[1].continuation_token, None);
    let so_far = ChatResponse::from_updates(read.updates).unwrap();
    assert_eq!(so_far.continuation_token, Some(token("resp_stream_123")));
}

/// The token belongs to one request in Rust. No later request can take it from the options of the caller.
#[test]
fn test_resumed_stream_error_clears_continuation_token() {
    let mut context = context();
    context.continues = Some("resp_stream_error".into());
    let error = json!({
        "type": "error",
        "code": "server_error",
        "message": "The response stream failed.",
        "param": null,
        "sequence_number": 2,
    });
    let read = stream_with(&[progress("resp_stream_error"), error], context);
    assert_eq!(read.error().kind(), ErrorKind::ChatClient);
    let text = read.error().to_string();
    assert!(
        text.contains("OpenAI streaming error: server_error"),
        "{text}"
    );
    assert_eq!(read.updates.len(), 1);
    assert_eq!(
        read.updates[0].continuation_token,
        Some(token("resp_stream_error"))
    );
}

#[test]
fn test_streaming_response_created_with_in_progress_status_sets_continuation_token() {
    let update = update(created("resp_created_123", "in_progress"));
    assert_eq!(update.continuation_token, Some(token("resp_created_123")));
}

#[test]
fn test_streaming_response_created_with_terminal_status_clears_continuation_token() {
    let id = "resp_created_terminal";
    for status in ["completed", "failed", "incomplete", "cancelled"] {
        let read = read_stream(body(&[progress(id), created(id, status)]), context());
        assert_eq!(
            read.updates[1].operation_state,
            Some(OperationState::Terminal)
        );
        assert_eq!(read.answer().continuation_token, None);
    }
}

#[test]
fn test_resumed_stream_terminal_created_event_clears_continuation_token() {
    let mut context = context();
    context.continues = Some("resp_created_cancelled".into());
    let events = [created("resp_created_cancelled", "cancelled")];
    let read = read_stream(body(&events), context);
    assert_eq!(read.answer().continuation_token, None);
}

#[test]
fn test_streaming_response_completed_no_continuation_token() {
    let answer = with(json!({"id": "resp_done_123", "conversation": {"id": "conv_done"}}));
    let event = json!({"type": "response.completed", "response": answer});
    let read = read_stream(body(&[event]), context());
    assert_eq!(read.updates[0].continuation_token, None);
}

#[test]
fn test_streaming_terminal_response_clears_aggregated_continuation_token() {
    for (status, reason) in [("failed", None), ("incomplete", Some("other"))] {
        let answer = with(json!({
            "id": "resp_terminal",
            "status": status,
            "incomplete_details": reason.map(|reason| json!({"reason": reason})),
        }));
        let end = json!({"type": format!("response.{status}"), "response": answer});
        let read = read_stream(body(&[progress("resp_terminal"), end]), context());
        assert_eq!(
            read.updates[0].continuation_token,
            Some(token("resp_terminal"))
        );
        assert_eq!(read.answer().continuation_token, None);
    }
}

#[test]
fn test_map_chat_to_agent_update_preserves_continuation_token() {
    let update = update(progress("resp_map_123"));
    let update = AgentResponseUpdate::from_chat(update, Some("test-agent"));
    assert_eq!(update.continuation_token, Some(token("resp_map_123")));
}

/// The last update itself says that the work ended. So a reader who stops there asks for nothing more.
#[test]
fn test_streaming_resume_drops_continuation_token_before_the_terminal_update() {
    let mut context = context();
    context.continues = Some("resp_bg".into());
    let end = json!({"type": "response.completed", "response": with(json!({"id": "resp_bg"}))});
    let read = read_stream(body(&[end]), context);
    assert_eq!(read.updates.len(), 1);
    let last = &read.updates[0];
    assert_eq!(last.operation_state, Some(OperationState::Terminal));
    assert_eq!(last.continuation_token, None);
}

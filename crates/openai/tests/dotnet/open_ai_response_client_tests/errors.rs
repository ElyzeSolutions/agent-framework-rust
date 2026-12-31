//! Errors in the middle of a stream.

use agent_framework_core::ChatOptions;
use agent_framework_core::types::ErrorKind;
use agent_framework_transport::ServiceError;
use serde_json::{Value, json};

use super::events::{Seen, about, answer, stream};
use crate::answers::set;
use crate::requests::hello;

const ID: &str = "resp_002";

/// An answer that starts, and then this event.
fn fails_with(error: Value) -> Seen {
    let mut failed = answer(ID, "failed", json!([]));
    set(&mut failed, json!({"error": error["error"]}));
    let events = [
        about("created", answer(ID, "in_progress", json!([]))),
        error,
        about("failed", failed),
    ];
    let seen = stream(&events, hello(ChatOptions::default()));
    assert_eq!(seen.updates.len(), 1);
    seen
}

#[test]
fn streaming_error_update_actual_erroneous_format_parses_correctly() {
    let text = "Content filter triggered";
    let details = json!({"message": text, "code": "content_filter", "param": "safety"});
    let seen = fails_with(json!({"type": "error", "sequence_number": 1, "error": details}));
    let error = seen.end.unwrap_err();
    assert!(error.message().contains(text), "{error}");
    let cause = error.downcast_ref::<ServiceError>().unwrap();
    assert_eq!(cause.message.as_deref(), Some(text));
    assert_eq!(cause.code.as_deref(), Some("content_filter"));
    assert_eq!(cause.param.as_deref(), Some("safety"));
}

#[test]
fn streaming_error_update_no_error_information_handles_gracefully() {
    let seen = fails_with(json!({"type": "error", "sequence_number": 1}));
    let error = seen.end.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ChatClient);
    let cause = error.downcast_ref::<ServiceError>().unwrap();
    assert_eq!(
        (&cause.message, &cause.code, &cause.param),
        (&None, &None, &None)
    );
}

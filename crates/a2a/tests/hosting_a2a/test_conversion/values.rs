//! Values that are no chat messages. In Python they are the input and the outputs of a workflow. Here the type of the input is enough.
//! `workflows` has the same with a workflow.

use agent_framework_a2a::{
    A2AValue, RunOutput, ValueKind, a2a_from_run, a2a_from_values, a2a_to_input, a2a_to_value,
};
use agent_framework_core::types::AgentResponse;
use schemars::JsonSchema;
use serde::Deserialize;

use super::*;

#[derive(Debug, PartialEq, Deserialize, JsonSchema)]
struct WorkflowInput {
    text: String,
    repeat: i32,
}

/// A part that does not fit is not looked at.
#[test]
fn test_a2a_to_workflow_run_validates_structured_input() {
    let parts = vec![
        Part::data(json!({"text": "go", "repeat": 2})),
        Part::raw(b"other".to_vec()).with_media_type("image/png"),
    ];
    let modes = modes(["application/json", "image/png"]);
    let value: WorkflowInput = a2a_to_input(&message(parts), Some(&modes)).unwrap();
    let expected = WorkflowInput {
        text: "go".to_owned(),
        repeat: 2,
    };
    assert_eq!(value, expected);
}

#[test]
fn test_a2a_to_workflow_run_rejects_invalid_structured_input() {
    let part = Part::data(json!({"text": "go", "repeat": "not_a_number"}));
    let error = a2a_to_input::<WorkflowInput>(&message(vec![part]), None).unwrap_err();
    assert!(error.message().contains("repeat"), "{error}");
}

#[test]
fn test_a2a_to_workflow_run_supports_text_and_binary_inputs() {
    let text: String = a2a_to_input(&message(vec![Part::text("hello")]), None).unwrap();
    assert_eq!(text, "hello");
    let kinds = ValueKind::of_schema(&json!({"type": "string", "format": "binary"}));
    let sent = message(vec![Part::raw(b"data".to_vec())]);
    let bytes = a2a_to_value(&sent, &kinds, None).unwrap();
    assert_eq!(bytes, A2AValue::Bytes(b"data".to_vec()));
}

#[test]
fn test_a2a_to_workflow_run_requires_one_compatible_part() {
    let parts = vec![Part::text("one"), Part::text("two")];
    let error = a2a_to_input::<String>(&message(parts), None).unwrap_err();
    assert!(
        error.message().contains("exactly one compatible"),
        "{error}"
    );
}

#[test]
fn test_a2a_from_workflow_run_converts_public_outputs() {
    let outputs = [
        A2AValue::from("hello"),
        b"data".to_vec().into(),
        json!({"count": 2}).into(),
    ];
    let parts = a2a_from_values(outputs, None).unwrap();
    let expected = [
        Part::text("hello"),
        Part::raw(b"data".to_vec()).with_media_type("application/octet-stream"),
        Part::data(json!({"count": 2})),
    ];
    assert_eq!(parts, expected);
    let answer = AgentResponse::new(vec![assistant(vec![Content::text("from agent")])]);
    let parts = a2a_from_run(RunOutput::Response(&answer), None).unwrap();
    assert_eq!(parts, [Part::text("from agent")]);
}

#[test]
fn test_a2a_from_workflow_run_serializes_structured_output_for_text_mode() {
    let convert = |names| {
        let output = [json!({"count": 2})];
        a2a_from_values(output, Some(&modes(names))).unwrap()
    };
    assert_eq!(convert(["text"]), [Part::text(r#"{"count":2}"#)]);
    let expected = [Part::data(json!({"count": 2}))];
    assert_eq!(convert(["application/json"]), expected);
}
